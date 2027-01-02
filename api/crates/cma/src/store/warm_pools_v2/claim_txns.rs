//! Transactional claim admission (Txn-1), adoption/detach (Txn-2), and abort activation.

#[path = "claim_custody.rs"]
mod claim_custody;
#[path = "claim_txns_fast.rs"]
mod claim_txns_fast;

use cma_am_mongo_primitives::guarded::transition_with_fence_where;
use cma_pools::{
    pool_claim_adoption_matches, pool_claim_replay_matches, ClaimBootstrapLane,
    ClaimTargetAdmission, PoolClaimDetachError, PoolClaimIdentity, PoolClaimParentWrite,
};
use layer2_core::{
    operation_keys::DeterministicKeyTree,
    warm_pool::{PoolClaimLease, WarmPoolStatus, SYSTEM_WARM_POOL_OWNER_ID},
    CompensationDebtKind, SubjectId,
};
use mongodb::{
    bson::{doc, Bson},
    ClientSession,
};

use super::{
    adapter_contract::DetachedHomeAuthority,
    documents::{
        decode_claim_lease, decode_lane_release, decode_target, encode_claim_lease, signed_u64,
    },
    ClaimGuardReceipt, MongoWarmPoolV2Store, Op1BClaimGuardInput, PreparedRefillGuardInput,
    WarmPoolV2StoreError,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::outbox_debts::{DebtResource, Origin, PoolClaimCleanupPayload};
use claim_custody::{cold_claim_fence, ClaimCustody};
use claim_txns_fast::GuardClaimParams;

impl MongoWarmPoolV2Store {
    pub(crate) fn with_refill_creator(mut self, registered_member: Option<&str>) -> Self {
        self.refill_creator = registered_member.map(str::to_owned);
        self
    }

    fn claim_guard_creator(&self, is_prepared_refill: bool) -> Option<&str> {
        self.refill_creator
            .as_deref()
            .filter(|_| is_prepared_refill)
    }

    pub(super) async fn tx_select_pool_and_guard_claim_impl(
        &self,
        input: &Op1BClaimGuardInput,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        // Build the allocation fence before reaching MongoDB so invalid shapes fail early.
        let fence = cold_claim_fence(&input.ctx)?;
        if input.pool_id.is_empty() || input.owner_id.as_str().is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("op1b_claim_guard_input"));
        }
        let claim_key = input.ctx.keys().pool_claim_lease_key().to_string();
        let claim_name =
            super::layer3_bridge::normalize_k8s_claim_name(&DeterministicKeyTree::pool_claim_name(
                &self.deployment_id,
                input.ctx.sandbox_id.as_str(),
                input.ctx.runtime_generation,
            ));
        let origin = Origin {
            resource: DebtResource::Sandbox(input.ctx.sandbox_id.clone()),
            sandbox_id: input.ctx.sandbox_id.clone(),
            owner_id: input.owner_id.clone(),
            op_id: input.ctx.lease.op_id.clone(),
            op_fence: input.ctx.lease.originating_fence(),
            write_fence: input.ctx.lease.op_fence,
        };
        let guard_record = super::detached_home::V2ClaimGuardRecord {
            debt_key: origin.debt_key(CompensationDebtKind::PoolClaimCleanup),
            claim_key: claim_key.clone(),
            claim_name: claim_name.clone(),
            pool_id: input.pool_id.clone(),
            op_id: input.ctx.lease.op_id.clone(),
            origin_fence: input.ctx.lease.originating_fence(),
            runtime_generation: input.ctx.runtime_generation,
        };
        let params = GuardClaimParams {
            pool_id: &input.pool_id,
            claim_key: claim_key.as_str(),
            claim_name: claim_name.as_str(),
            origin: &origin,
            is_prepared_refill: false,
            allow_cold_fallback_activation: input.allow_cold_fallback_activation,
            now_ms: input.now_ms,
        };
        let _pool_guard = self.outbox.writes.lock_pool(params.pool_id).await;
        if let Some(receipt) = self
            .try_fast_select_pool_and_guard_claim(
                &input.ctx,
                &input.owner_id,
                &fence,
                &guard_record,
                &params,
            )
            .await?
        {
            return Ok(receipt);
        }

        let fence_ref = &fence;
        let guard_record_ref = &guard_record;
        let params_ref = &params;
        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                // Take a fenced write on the parent Sandbox in Txn-1 so rollback
                // serializes against this claim guard and observes it durably.
                self.record_claim_guard_on_sandbox(
                    tx,
                    &input.ctx,
                    &input.owner_id,
                    fence_ref,
                    guard_record_ref,
                )
                .await?;

                self.guard_claim_in_session(tx, params_ref).await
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
        let claim_name =
            super::layer3_bridge::normalize_k8s_claim_name(&DeterministicKeyTree::pool_claim_name(
                &self.deployment_id,
                input.sandbox_id.as_str(),
                input.generation,
            ));
        let origin = Origin {
            resource: DebtResource::Sandbox(input.sandbox_id.clone()),
            sandbox_id: input.sandbox_id.clone(),
            owner_id: SubjectId::new(SYSTEM_WARM_POOL_OWNER_ID),
            op_id: input.op_id.clone(),
            op_fence: input.op_fence,
            write_fence: input.op_fence,
        };
        let params = GuardClaimParams {
            pool_id: &input.pool_id,
            claim_key: claim_key.as_str(),
            claim_name: claim_name.as_str(),
            origin: &origin,
            is_prepared_refill: true,
            allow_cold_fallback_activation: false,
            now_ms: input.now_ms,
        };
        let _pool_guard = self.outbox.writes.lock_pool(params.pool_id).await;
        if let Some(receipt) = self.try_fast_guard_claim(None, &params).await? {
            return Ok(receipt);
        }
        let params_ref = &params;
        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move { self.guard_claim_in_session(tx, params_ref).await })
        })
        .await
    }

    // formal: blocked — Replay an existing lease, or count one new lease on an admitted target. | mongodb::ClientSession | cma_pools::{pool_claim_replay_matches, plan_claim_target_admission} decide, and every admission has its own arm. | store::warm_pools_v2::tests::claim_txn_tests::tx_claim_guard_promotes_sole_bootstrap_preparing_default_when_enabled
    async fn guard_claim_in_session(
        &self,
        tx: &mut ClientSession,
        params: &GuardClaimParams<'_>,
    ) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
        let payload = PoolClaimCleanupPayload {
            claim_key: params.claim_key.to_owned(),
            pool_id: params.pool_id.to_owned(),
            claim_name: params.claim_name.to_owned(),
            sandbox_id: params.origin.sandbox_id.as_str().to_owned(),
            is_prepared_refill: params.is_prepared_refill,
            claim_uid: None,
            last_known_sandbox_name: None,
            last_known_sandbox_uid: None,
            last_known_pvc_uid: None,
        };

        // Idempotent replay: an existing lease under the same claim_key never double-increments active_claims.
        let existing_raw = self
            .pools
            .native_claim_lease_in_session(params.claim_key, &mut *tx)
            .await?;
        if let Some(existing_raw) = &existing_raw {
            let existing = decode_claim_lease(existing_raw)?;
            if !pool_claim_replay_matches(
                PoolClaimIdentity {
                    pool_id: &existing.pool_id,
                    sandbox_id: &existing.sandbox_id,
                    claim_name: &existing.claim_name,
                    owner_id: &existing.owner_id,
                    op_id: &existing.op_id,
                    origin_fence: existing.op_fence,
                },
                PoolClaimIdentity {
                    pool_id: params.pool_id,
                    sandbox_id: params.origin.sandbox_id.as_str(),
                    claim_name: params.claim_name,
                    owner_id: params.origin.owner_id.as_str(),
                    op_id: &params.origin.op_id,
                    origin_fence: params.origin.op_fence,
                },
            ) {
                return Err(WarmPoolV2StoreError::Conflict(
                    "pool_claim_lease_replay_mismatch",
                ));
            }
        }
        // The cleanup guard is the claim's custody record. Write or read it before any
        // lease or target write; an aborted transaction discards a new guard.
        let (debt_key, guard) = self
            .outbox
            .insert_pool_claim_guard_with_creator(
                tx,
                params.origin,
                &payload,
                self.claim_guard_creator(params.is_prepared_refill),
                params.now_ms,
            )
            .await?;
        if self
            .claim_custody(tx, &debt_key, &guard, existing_raw.is_some())
            .await?
            == ClaimCustody::Replay
        {
            return Ok(params.receipt(debt_key, true, false));
        }

        let target_raw = self
            .targets
            .find_one(doc! { "_id": params.pool_id })
            .session(&mut *tx)
            .await?
            .ok_or(WarmPoolV2StoreError::NotFound)?;
        let target_doc = decode_target(&target_raw)?;

        // Replay above retains original custody. Only enabled defaults and exact-shape
        // cold definitions can grant a new lease, and a cold definition never refills.
        let target = &target_doc.target;
        let admission = |lane| params.target_admission(target, lane);
        let mut plan = admission(ClaimBootstrapLane::Unread);
        if plan == ClaimTargetAdmission::ReadBootstrapLane {
            let lane_raw = self
                .lane_releases
                .find_one(doc! { "_id": target.lane().as_str() })
                .session(&mut *tx)
                .await?;
            let lane_doc = lane_raw.as_ref().map(decode_lane_release).transpose()?;
            let release = lane_doc.as_ref().map(|document| &document.release);
            plan = admission(ClaimBootstrapLane::Observed {
                active_default: release
                    .and_then(|release| release.active_default_pool_id.as_deref()),
                candidate: release.and_then(|release| {
                    release
                        .candidate
                        .as_ref()
                        .map(|candidate| candidate.pool_id.as_str())
                }),
            });
        }

        let promoted_from_preparing = match plan {
            ClaimTargetAdmission::IncrementActive => {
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
            ClaimTargetAdmission::PromoteBootstrap => {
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
            ClaimTargetAdmission::Refuse | ClaimTargetAdmission::ReadBootstrapLane => {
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
        self.pools
            .insert_native_claim_lease_in_session(lease_doc, &mut *tx)
            .await?;

        Ok(params.receipt(debt_key, false, promoted_from_preparing))
    }

    pub(super) async fn tx_commit_adoption_and_detach_with_wake_impl(
        &self,
        claim_key: &str,
        debt_key: &str,
        sandbox_ctx: &OperationContext,
        authority: &DetachedHomeAuthority,
        now_ms: i64,
    ) -> Result<(Option<String>, bool), WarmPoolV2StoreError> {
        if claim_key.is_empty() || debt_key.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("adopt_detach_keys"));
        }
        let _pool_guard = self.outbox.writes.lock_pool(&authority.pool_id).await;
        if let Some(pool_id) = self
            .try_fast_commit_adoption_and_detach(
                claim_key,
                debt_key,
                sandbox_ctx,
                authority,
                now_ms,
            )
            .await?
        {
            return Ok((Some(pool_id), false));
        }
        let authority_doc = mongodb::bson::serialize_to_document(authority)
            .map_err(|_| WarmPoolV2StoreError::Invalid("detached_home_authority"))?;
        let authority_ref = &authority_doc;
        // Adoption fails once rollback fences the Create. The cleanup guard retains custody.
        let fence = cold_claim_fence(sandbox_ctx)?;
        let fence_ref = &fence;
        let decremented = self
            .run_snapshot_tx(|tx, _| {
                Box::pin(async move {
                    let adopted = transition_with_fence_where(
                        &self.sandboxes,
                        tx,
                        sandbox_ctx.sandbox_id.as_str(),
                        sandbox_ctx.lease.op_fence,
                        "provisioning",
                        fence_ref.clone(),
                        doc! {
                            "$set": {
                                "warm_pool_v2_detached_authority": authority_ref.clone(),
                            }
                        },
                    )
                    .await?;
                    self.finish_claim_parent_write(
                        tx,
                        sandbox_ctx,
                        PoolClaimParentWrite::Adopt,
                        adopted,
                    )
                    .await?;
                    self.detach_lease_and_clear_guard_in_session(
                        tx,
                        claim_key,
                        debt_key,
                        Some(&authority.pool_id),
                        now_ms,
                    )
                    .await
                })
            })
            .await?;
        let wake = decremented.is_some();
        Ok((decremented, wake))
    }

    pub(super) async fn tx_commit_adoption_and_detach_impl(
        &self,
        claim_key: &str,
        debt_key: &str,
        sandbox_ctx: &OperationContext,
        authority: &DetachedHomeAuthority,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        Ok(self
            .tx_commit_adoption_and_detach_with_wake_impl(
                claim_key,
                debt_key,
                sandbox_ctx,
                authority,
                now_ms,
            )
            .await?
            .0)
    }

    // formal: blocked — MongoDB ClientSession settles the guard before Pools detaches the lease in the same session. | tx_claim_guard_replay_and_adoption_preserve_exact_i64_active_claims
    pub(super) async fn detach_lease_and_clear_guard_in_session(
        &self,
        tx: &mut ClientSession,
        claim_key: &str,
        debt_key: &str,
        authority_pool_id: Option<&str>,
        now_ms: i64,
    ) -> Result<Option<String>, WarmPoolV2StoreError> {
        // Cleanup owns a Pending guard. Reject adoption before it can conflict
        // with that cleanup's lease deletion or counter decrement.
        let payload = self
            .outbox
            .settle_pool_claim_guard_on_adopt(tx, debt_key, now_ms)
            .await?;
        if !pool_claim_adoption_matches(
            claim_key,
            authority_pool_id,
            &payload.claim_key,
            &payload.pool_id,
        ) {
            return Err(WarmPoolV2StoreError::Conflict(
                "pool_claim_adoption_identity",
            ));
        }
        self.pools
            .detach_adopted_claim_in_session(tx, claim_key, &payload.pool_id, now_ms)
            .await
            .map_err(detach_refusal)
    }
}

/// Keep each refusal of the lease detach under the store error it always had.
// formal: blocked — Map the refusals of the pool store to the errors of this store. | mongodb::error::Error | The match names every variant, and the named test checks each text. | store::warm_pools_v2::claim_txns::tests::every_detach_refusal_keeps_its_store_error
fn detach_refusal(refusal: PoolClaimDetachError) -> WarmPoolV2StoreError {
    match refusal {
        PoolClaimDetachError::Mongo(error) => WarmPoolV2StoreError::Mongo(error),
        PoolClaimDetachError::PoolIdType
        | PoolClaimDetachError::PoolIdMalformed
        | PoolClaimDetachError::DifferentPool => WarmPoolV2StoreError::Invalid("pool_id"),
        PoolClaimDetachError::TargetUnmatched => {
            WarmPoolV2StoreError::Conflict("active_claims_underflow")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_detach_refusal_keeps_its_store_error() {
        let driver = mongodb::error::Error::custom("driver");
        let WarmPoolV2StoreError::Mongo(kept) = detach_refusal(PoolClaimDetachError::Mongo(driver))
        else {
            panic!("a driver error stays a driver error");
        };
        assert_eq!(kept.get_custom::<&str>(), Some(&"driver"));
        for refusal in [
            PoolClaimDetachError::PoolIdType,
            PoolClaimDetachError::PoolIdMalformed,
        ] {
            assert!(matches!(
                detach_refusal(refusal),
                WarmPoolV2StoreError::Invalid("pool_id")
            ));
        }
        assert!(matches!(
            detach_refusal(PoolClaimDetachError::TargetUnmatched),
            WarmPoolV2StoreError::Conflict("active_claims_underflow")
        ));
    }
}
