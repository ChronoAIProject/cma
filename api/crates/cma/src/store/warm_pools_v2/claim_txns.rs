//! Transactional claim admission (Txn-1), adoption/detach (Txn-2), and abort activation.

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence, FenceCheck, TransitionOutcome,
};
use layer2_core::{
    operation_keys::DeterministicKeyTree,
    warm_pool::{
        admit, PoolClaimLease, WarmPoolAdmissionDecision, WarmPoolAdmissionRequest,
        WarmPoolAdmissionState, WarmPoolMode, WarmPoolStatus, SYSTEM_WARM_POOL_OWNER_ID,
    },
    SubjectId,
};
use mongodb::{
    bson::{doc, Bson},
    ClientSession,
};

use super::{
    adapter_contract::DetachedHomeAuthority,
    documents::{
        decode_claim_lease, decode_lane_release, decode_target, encode_claim_lease, read_str,
        signed_u64,
    },
    ClaimGuardReceipt, MongoWarmPoolV2Store, Op1BClaimGuardInput, PreparedRefillGuardInput,
    WarmPoolV2StoreError,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::{
    outbox_debts::{DebtResource, GuardOutcome, Origin, PoolClaimCleanupPayload},
    sandbox_admission::atomic_create::cold_allocation_dispatch,
};

impl MongoWarmPoolV2Store {
    pub(super) async fn tx_select_pool_and_guard_claim_impl(
        &self,
        input: &Op1BClaimGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        // Exact alv2 B2 cold allocation fence validation before touching Mongo.
        cold_allocation_dispatch(&input.ctx)
            .map_err(|_| WarmPoolV2StoreError::Invalid("cold_allocation_dispatch"))?;
        if input.pool_id.is_empty() || input.owner_id.as_str().is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("op1b_claim_guard_input"));
        }
        let expected_fence = signed_u64(input.ctx.lease.op_fence, "op_fence")?;
        let claim_key = input.ctx.keys().pool_claim_lease_key().to_string();
        let claim_name = DeterministicKeyTree::pool_claim_name(
            &self.deployment_id,
            input.ctx.sandbox_id.as_str(),
            input.ctx.runtime_generation,
        );
        let origin = Origin {
            resource: DebtResource::Sandbox(input.ctx.sandbox_id.clone()),
            sandbox_id: input.ctx.sandbox_id.clone(),
            owner_id: input.owner_id.clone(),
            op_id: input.ctx.lease.op_id.clone(),
            op_fence: input.ctx.lease.originating_fence(),
            write_fence: input.ctx.lease.op_fence,
        };
        let claim_key_ref = claim_key.as_str();
        let claim_name_ref = claim_name.as_str();
        let origin_ref = &origin;

        self.run_snapshot_tx(|tx| {
            Box::pin(async move {
                // Verify live Sandbox op_lease fence + server-clock deadline ($$NOW < deadline_at_ms).
                let sandbox_row = self
                    .sandboxes
                    .find_one(doc! {
                        "_id": input.ctx.sandbox_id.as_str(),
                        "status": "provisioning",
                        "op_lease.op_id": &input.ctx.lease.op_id,
                        "op_lease.op_fence": expected_fence,
                        "$expr": {
                            "$gt": ["$op_lease.deadline_at_ms", { "$toLong": "$$NOW" }],
                        },
                    })
                    .projection(doc! { "_id": 1, "owner": 1 })
                    .session(&mut *tx)
                    .await?;
                let Some(sandbox_row) = sandbox_row else {
                    return Err(
                        match check_fence(
                            &self.sandboxes,
                            tx,
                            input.ctx.sandbox_id.as_str(),
                            input.ctx.lease.op_fence,
                        )
                        .await?
                        {
                            FenceCheck::StaleFence => WarmPoolV2StoreError::StaleFence,
                            FenceCheck::Current | FenceCheck::Superseded => {
                                WarmPoolV2StoreError::Superseded
                            }
                        },
                    );
                };
                if sandbox_row.get_str("owner").ok() != Some(input.owner_id.as_str()) {
                    return Err(WarmPoolV2StoreError::Invalid("sandbox_owner_mismatch"));
                }

                self.guard_claim_in_session(
                    tx,
                    GuardClaimParams {
                        pool_id: &input.pool_id,
                        claim_key: claim_key_ref,
                        claim_name: claim_name_ref,
                        origin: origin_ref,
                        is_prepared_refill: false,
                        allow_cold_fallback_activation: input.allow_cold_fallback_activation,
                        now_ms: input.now_ms,
                    },
                )
                .await
            })
        })
        .await
    }

    pub(super) async fn tx_select_pool_for_prepared_refill_impl(
        &self,
        input: &PreparedRefillGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        if input.pool_id.is_empty()
            || input.op_id.is_empty()
            || input.op_fence == 0
            || input.generation == 0
        {
            return Err(WarmPoolV2StoreError::Invalid("prepared_refill_input"));
        }
        let keys = DeterministicKeyTree::new(
            input.sandbox_id.as_str(),
            input.op_id.as_str(),
            input.op_fence,
        );
        let claim_key = keys.pool_claim_lease_key().to_string();
        let claim_name = DeterministicKeyTree::pool_claim_name(
            &self.deployment_id,
            input.sandbox_id.as_str(),
            input.generation,
        );
        let origin = Origin {
            resource: DebtResource::Sandbox(input.sandbox_id.clone()),
            sandbox_id: input.sandbox_id.clone(),
            owner_id: SubjectId::new(SYSTEM_WARM_POOL_OWNER_ID),
            op_id: input.op_id.clone(),
            op_fence: input.op_fence,
            write_fence: input.op_fence,
        };
        let claim_key_ref = claim_key.as_str();
        let claim_name_ref = claim_name.as_str();
        let origin_ref = &origin;

        self.run_snapshot_tx(|tx| {
            Box::pin(async move {
                self.guard_claim_in_session(
                    tx,
                    GuardClaimParams {
                        pool_id: &input.pool_id,
                        claim_key: claim_key_ref,
                        claim_name: claim_name_ref,
                        origin: origin_ref,
                        is_prepared_refill: true,
                        allow_cold_fallback_activation: false,
                        now_ms: input.now_ms,
                    },
                )
                .await
            })
        })
        .await
    }

    async fn guard_claim_in_session(
        &self,
        tx: &mut ClientSession,
        params: GuardClaimParams<'_>,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        let payload = PoolClaimCleanupPayload {
            claim_key: params.claim_key.to_owned(),
            pool_id: params.pool_id.to_owned(),
            claim_name: params.claim_name.to_owned(),
            sandbox_id: params.origin.sandbox_id.as_str().to_owned(),
            is_prepared_refill: params.is_prepared_refill,
            last_known_sandbox_name: None,
        };

        // Idempotent replay: an existing lease under the same claim_key never double-increments active_claims.
        if let Some(existing_raw) = self
            .claim_leases
            .find_one(doc! { "_id": params.claim_key })
            .session(&mut *tx)
            .await?
        {
            let existing = decode_claim_lease(&existing_raw)?;
            if existing.lease.pool_id != params.pool_id
                || existing.lease.sandbox_id != params.origin.sandbox_id.as_str()
                || existing.lease.claim_name != params.claim_name
            {
                return Err(WarmPoolV2StoreError::Conflict(
                    "pool_claim_lease_replay_mismatch",
                ));
            }
            let (debt_key, _) = self
                .outbox
                .insert_pool_claim_guard(tx, params.origin, &payload, params.now_ms)
                .await?;
            return Ok(ClaimGuardReceipt {
                claim_key: params.claim_key.to_owned(),
                claim_name: params.claim_name.to_owned(),
                pool_id: params.pool_id.to_owned(),
                debt_key,
                op_id: params.origin.op_id.clone(),
                op_fence: params.origin.op_fence,
                replayed: true,
                promoted_from_preparing: false,
            });
        }

        let target_raw = self
            .targets
            .find_one(doc! { "_id": params.pool_id })
            .session(&mut *tx)
            .await?
            .ok_or(WarmPoolV2StoreError::NotFound)?;
        let target_doc = decode_target(&target_raw)?;

        let mut state =
            WarmPoolAdmissionState::new(target_doc.target.status, target_doc.target.mode);
        state.active_claims = target_doc.target.active_claims;
        state.allow_cold_fallback_activation = params.allow_cold_fallback_activation;
        if target_doc.target.mode == WarmPoolMode::LaneDefault
            && target_doc.target.status == WarmPoolStatus::Preparing
        {
            let lane_raw = self
                .lane_releases
                .find_one(doc! { "_id": target_doc.target.lane().as_str() })
                .session(&mut *tx)
                .await?;
            let is_sole = match lane_raw {
                None => true,
                Some(raw) => {
                    let lane_doc = decode_lane_release(&raw)?;
                    lane_doc.release.active_default_pool_id.is_none()
                        && lane_doc
                            .release
                            .candidate
                            .as_ref()
                            .is_none_or(|c| c.pool_id == target_doc.target.pool_id)
                }
            };
            state.is_sole_bootstrap_default = is_sole;
        }

        let promoted_from_preparing = match admit(state, WarmPoolAdmissionRequest::Claim) {
            WarmPoolAdmissionDecision::Admit => {
                let updated = self
                    .targets
                    .update_one(
                        doc! {
                            "_id": params.pool_id,
                            "status": WarmPoolStatus::Active.as_str(),
                        },
                        doc! {
                            "$inc": { "active_claims": 1_i64 },
                            "$set": { "updated_at_ms": params.now_ms },
                        },
                    )
                    .session(&mut *tx)
                    .await?;
                if updated.matched_count != 1 {
                    return Err(WarmPoolV2StoreError::Conflict("pool_status_raced"));
                }
                false
            }
            WarmPoolAdmissionDecision::PromoteToActiveAndAdmit => {
                let updated = self
                    .targets
                    .update_one(
                        doc! {
                            "_id": params.pool_id,
                            "status": WarmPoolStatus::Preparing.as_str(),
                        },
                        doc! {
                            "$inc": { "active_claims": 1_i64 },
                            "$set": {
                                "status": WarmPoolStatus::Active.as_str(),
                                "updated_at_ms": params.now_ms,
                            },
                        },
                    )
                    .session(&mut *tx)
                    .await?;
                if updated.matched_count != 1 {
                    return Err(WarmPoolV2StoreError::Conflict(
                        "pool_bootstrap_promote_raced",
                    ));
                }
                let _ = self
                    .lane_releases
                    .update_one(
                        doc! {
                            "_id": target_doc.target.lane().as_str(),
                            "active_default_pool_id": Bson::Null,
                        },
                        doc! {
                            "$set": {
                                "active_default_pool_id": params.pool_id,
                                "active_image": &target_doc.image,
                                "release_seq": signed_u64(target_doc.target.release_seq, "release_seq")?,
                                "candidate": Bson::Null,
                                "updated_at_ms": params.now_ms,
                            }
                        },
                    )
                    .session(&mut *tx)
                    .await?;
                true
            }
            _ => {
                return Err(WarmPoolV2StoreError::NotWritable {
                    status: target_doc.target.status,
                });
            }
        };

        let lease = PoolClaimLease {
            claim_key: params.claim_key.to_owned(),
            pool_id: params.pool_id.to_owned(),
            sandbox_id: params.origin.sandbox_id.as_str().to_owned(),
            owner_id: params.origin.owner_id.as_str().to_owned(),
            claim_name: params.claim_name.to_owned(),
            op_id: params.origin.op_id.clone(),
            op_fence: params.origin.op_fence,
            created_at_ms: params.now_ms,
        };
        let lease_doc = encode_claim_lease(&lease)?;
        self.claim_leases
            .insert_one(lease_doc)
            .session(&mut *tx)
            .await?;
        let (debt_key, _) = self
            .outbox
            .insert_pool_claim_guard(tx, params.origin, &payload, params.now_ms)
            .await?;

        Ok(ClaimGuardReceipt {
            claim_key: params.claim_key.to_owned(),
            claim_name: params.claim_name.to_owned(),
            pool_id: params.pool_id.to_owned(),
            debt_key,
            op_id: params.origin.op_id.clone(),
            op_fence: params.origin.op_fence,
            replayed: false,
            promoted_from_preparing,
        })
    }

    pub(super) async fn tx_commit_adoption_and_detach_impl(
        &self,
        claim_key: &str,
        debt_key: &str,
        sandbox_ctx: &OperationContext,
        authority: &DetachedHomeAuthority,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        if claim_key.is_empty() || debt_key.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("adopt_detach_keys"));
        }
        let authority_doc = mongodb::bson::serialize_to_document(authority)
            .map_err(|_| WarmPoolV2StoreError::Invalid("detached_home_authority"))?;
        let authority_ref = &authority_doc;

        self.run_snapshot_tx(|tx| {
            Box::pin(async move {
                match transition_with_fence(
                    &self.sandboxes,
                    tx,
                    sandbox_ctx.sandbox_id.as_str(),
                    sandbox_ctx.lease.op_fence,
                    "provisioning",
                    doc! {
                        "$set": {
                            "warm_pool_v2_detached_authority": authority_ref.clone(),
                        }
                    },
                )
                .await?
                {
                    TransitionOutcome::Applied => {}
                    TransitionOutcome::StaleFence => return Err(WarmPoolV2StoreError::StaleFence),
                    TransitionOutcome::Superseded => return Err(WarmPoolV2StoreError::Superseded),
                }
                self.detach_lease_and_clear_guard_in_session(tx, claim_key, debt_key, now_ms)
                    .await
            })
        })
        .await
    }

    pub(super) async fn tx_commit_prepared_adoption_impl(
        &self,
        claim_key: &str,
        debt_key: &str,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        if claim_key.is_empty() || debt_key.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("prepared_adopt_keys"));
        }
        self.run_snapshot_tx(|tx| {
            Box::pin(async move {
                self.detach_lease_and_clear_guard_in_session(tx, claim_key, debt_key, now_ms)
                    .await
            })
        })
        .await
    }

    async fn detach_lease_and_clear_guard_in_session(
        &self,
        tx: &mut ClientSession,
        claim_key: &str,
        debt_key: &str,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        let deleted = self
            .claim_leases
            .find_one_and_delete(doc! { "_id": claim_key })
            .session(&mut *tx)
            .await?;
        let decremented_pool_id = if let Some(lease_doc) = deleted {
            let pool_id = read_str(&lease_doc, "pool_id")?.to_owned();
            let updated = self
                .targets
                .update_one(
                    doc! {
                        "_id": &pool_id,
                        "active_claims": { "$gte": 1_i64 },
                    },
                    doc! {
                        "$inc": { "active_claims": -1_i64 },
                        "$set": {
                            "last_detached_at_ms": now_ms,
                            "updated_at_ms": now_ms,
                        },
                    },
                )
                .session(&mut *tx)
                .await?;
            if updated.matched_count != 1 {
                return Err(WarmPoolV2StoreError::Conflict("active_claims_underflow"));
            }
            Some(pool_id)
        } else {
            None
        };
        self.outbox
            .settle_pool_claim_guard_on_adopt(tx, debt_key, now_ms)
            .await?;
        Ok(decremented_pool_id)
    }

    pub(super) async fn tx_activate_pool_claim_cleanup_on_abort_impl(
        &self,
        debt_key: &str,
        last_known_sandbox_name: Option<&str>,
        now_ms: i64,
    ) -> Result<GuardOutcome, WarmPoolV2StoreError> {
        if debt_key.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("debt_key"));
        }
        self.run_snapshot_tx(|tx| {
            Box::pin(async move {
                Ok(self
                    .outbox
                    .activate_pool_claim_guard_on_abort(
                        tx,
                        debt_key,
                        last_known_sandbox_name,
                        now_ms,
                    )
                    .await?)
            })
        })
        .await
    }
}

struct GuardClaimParams<'a> {
    pool_id: &'a str,
    claim_key: &'a str,
    claim_name: &'a str,
    origin: &'a Origin,
    is_prepared_refill: bool,
    allow_cold_fallback_activation: bool,
    now_ms: i64,
}
