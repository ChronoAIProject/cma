//! Admin warm-pool 3-state idempotency admission reusing `operation_claims`.
//!
//! Per PE Confirmation #4, zero 4th Mongo collection is introduced: admin write
//! admission and settled replay receipts share the existing `operation_claims`
//! collection and its `operation_outcome_expiry` TTL index.

use cma_am_mongo_primitives::guarded::PreemptionOutcome;
use layer2_core::warm_pool::{
    admit, pool_shard_id, PoolOpKind, PoolOpLease, WarmPoolAdmissionDecision,
    WarmPoolAdmissionRequest, WarmPoolAdmissionState, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    MAX_TARGET_REPLICAS,
};
use mongodb::{
    bson::{doc, Bson},
    ClientSession,
};

use super::{
    admin_ledger::{
        admin_payload_digest, hex_to_32_bytes, insert_admin_claim_in_session, operation_claim_id,
    },
    documents::{
        decode_lane_release, decode_target, encode_serde, encode_target, AdminSettledOutcome,
        PendingAdminSettlement,
    },
    lease_ops::install_monotonic_pool_lease,
    AdminAdmitOutcome, AdminOpSettlementKey, AdminPoolWriteKind, AdminPoolWriteRequest,
    MongoWarmPoolV2Store, WarmPoolTargetDoc, WarmPoolV2StoreError,
};

impl MongoWarmPoolV2Store {
    pub(super) async fn tx_admin_admit_pool_op_impl(
        &self,
        req: &AdminPoolWriteRequest,
    ) -> Result<AdminAdmitOutcome, WarmPoolV2StoreError> {
        if req.subject.is_empty()
            || req.route.is_empty()
            || req.idempotency_key.as_deref().is_some_and(str::is_empty)
            || req.pool_id.is_empty()
            || req.op_id.is_empty()
            || req.owner_member.is_empty()
        {
            return Err(WarmPoolV2StoreError::Invalid("admin_pool_write_request"));
        }
        let id_doc = req
            .idempotency_key
            .as_deref()
            .map(|key| operation_claim_id(&req.subject, &req.route, key));
        let digest_hex = match &req.payload_digest_override {
            Some(digest) => digest.clone(),
            None => admin_payload_digest(req)?,
        };
        let fingerprint = hex_to_32_bytes(&digest_hex)?;

        let id_ref = id_doc.as_ref();
        let digest_ref = digest_hex.as_str();
        let fp_ref = &fingerprint;

        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                // 1. Check existing idempotency ledger entry in operation_claims (if keyed).
                if let Some(id_doc) = id_ref {
                    if let Some(existing) = self
                        .operation_claims
                        .find_one(doc! { "_id": id_doc.clone() })
                        .session(&mut *tx)
                        .await?
                    {
                        let stored_digest = existing.get_str("payload_digest").map_err(|_| {
                            WarmPoolV2StoreError::Invalid("operation_claim.payload_digest")
                        })?;
                        if stored_digest != digest_ref {
                            return Ok(AdminAdmitOutcome::PayloadMismatch);
                        }
                        let target_raw = self
                            .targets
                            .find_one(doc! { "_id": &req.pool_id })
                            .session(&mut *tx)
                            .await?
                            .ok_or(WarmPoolV2StoreError::NotFound)?;
                        let target = decode_target(&target_raw)?;
                        if let Some(Bson::Binary(bin)) = existing.get("outcome") {
                            let outcome: AdminSettledOutcome = serde_json::from_slice(&bin.bytes)
                                .map_err(|_| {
                                WarmPoolV2StoreError::Invalid("operation_claim.outcome")
                            })?;
                            return Ok(AdminAdmitOutcome::SettledReplay { target, outcome });
                        }
                        return Ok(AdminAdmitOutcome::Accepted {
                            target,
                            is_replay: true,
                        });
                    }
                }

                let pending_settlement =
                    req.idempotency_key
                        .as_ref()
                        .map(|key| PendingAdminSettlement {
                            op_id: req.op_id.clone(),
                            key: AdminOpSettlementKey {
                                subject: req.subject.clone(),
                                route: req.route.clone(),
                                idempotency_key: key.clone(),
                                status_code: 200,
                            },
                        });

                // 2. Apply domain mutation under revision CAS + 5-state concurrency matrix.
                let (target, immediate_settled) = match &req.kind {
                    AdminPoolWriteKind::CreateOrUpdate {
                        image,
                        lane,
                        target_replicas,
                        isolation_profile_sha256,
                    } => {
                        if image.trim().is_empty() || *target_replicas > MAX_TARGET_REPLICAS {
                            return Err(WarmPoolV2StoreError::Invalid("admin_create_or_update"));
                        }
                        match self
                            .targets
                            .find_one(doc! { "_id": &req.pool_id })
                            .session(&mut *tx)
                            .await?
                        {
                            None => {
                                if req.expected_revision.is_some() {
                                    return Ok(AdminAdmitOutcome::NotFound);
                                }
                                let lease = PoolOpLease::successor(
                                    None,
                                    req.op_id.clone(),
                                    PoolOpKind::ResizePool,
                                    req.owner_member.clone(),
                                    req.now_ms,
                                )
                                .ok_or(WarmPoolV2StoreError::Invalid("admin_op_lease"))?;
                                let lease_fence = lease.op_fence;
                                let row = WarmPoolTargetDoc {
                                    target: WarmPoolTarget {
                                        pool_id: req.pool_id.clone(),
                                        shard_id: pool_shard_id(&req.pool_id),
                                        lane_machine: lane.is_machine(),
                                        mode: req
                                            .mode_override
                                            .unwrap_or(WarmPoolMode::OperatorCustom),
                                        status: WarmPoolStatus::Preparing,
                                        isolation_profile_sha256: isolation_profile_sha256.clone(),
                                        target_replicas: *target_replicas,
                                        operator_replicas: Some(*target_replicas),
                                        active_claims: 0,
                                        release_seq: 0,
                                        retire_eligible_after_ms: None,
                                        last_detached_at_ms: req.now_ms,
                                        idle_ttl_ms: None,
                                        op_lease: Some(lease),
                                    },
                                    image: image.clone(),
                                    configuration: req.configuration.clone(),
                                    binding: None,
                                    revision: 1,
                                    last_op_fence: lease_fence,
                                    pending_admin_settlement: pending_settlement.clone(),
                                    observed_ready_replicas: 0,
                                    observed_spec_replicas: 0,
                                    last_reconciled_at_ms: None,
                                    last_error: None,
                                    created_at_ms: req.now_ms,
                                    updated_at_ms: req.now_ms,
                                };
                                let encoded = encode_target(&row)?;
                                self.targets.insert_one(encoded).session(&mut *tx).await?;
                                (row, None)
                            }
                            Some(raw) => {
                                let current = decode_target(&raw)?;
                                if req
                                    .expected_revision
                                    .is_some_and(|rev| current.revision != rev)
                                {
                                    return Ok(AdminAdmitOutcome::RevisionConflict);
                                }
                                let Some(updated) = self
                                    .apply_resize_in_session(
                                        tx,
                                        req,
                                        &current,
                                        *target_replicas,
                                        pending_settlement.as_ref(),
                                    )
                                    .await?
                                else {
                                    return Ok(AdminAdmitOutcome::PoolNotWritable {
                                        status: current.target.status,
                                    });
                                };
                                (updated, None)
                            }
                        }
                    }
                    AdminPoolWriteKind::Resize { .. } | AdminPoolWriteKind::Reconcile => {
                        let override_replicas = match &req.kind {
                            AdminPoolWriteKind::Resize { target_replicas } => {
                                Some(*target_replicas)
                            }
                            _ => None,
                        };
                        match self
                            .admit_existing_target_resize(
                                tx,
                                req,
                                override_replicas,
                                pending_settlement.as_ref(),
                            )
                            .await?
                        {
                            ExistingResizeOutcome::Updated(doc) => (*doc, None),
                            ExistingResizeOutcome::NotFound => {
                                return Ok(AdminAdmitOutcome::NotFound)
                            }
                            ExistingResizeOutcome::RevisionConflict => {
                                return Ok(AdminAdmitOutcome::RevisionConflict);
                            }
                            ExistingResizeOutcome::NotWritable(status) => {
                                return Ok(AdminAdmitOutcome::PoolNotWritable { status });
                            }
                        }
                    }
                    AdminPoolWriteKind::Delete => {
                        let Some(raw) = self
                            .targets
                            .find_one(doc! { "_id": &req.pool_id })
                            .session(&mut *tx)
                            .await?
                        else {
                            return Ok(AdminAdmitOutcome::NotFound);
                        };
                        let current = decode_target(&raw)?;
                        let is_sole_active = self
                            .is_sole_active_lane_default_in_session(tx, &current)
                            .await?;
                        let mut state =
                            WarmPoolAdmissionState::new(current.target.status, current.target.mode);
                        state.is_sole_active_lane_default = is_sole_active;
                        state.active_claims = current.target.active_claims;

                        match admit(state, WarmPoolAdmissionRequest::RetireOrDelete) {
                            WarmPoolAdmissionDecision::Admit
                            | WarmPoolAdmissionDecision::Preempt => {
                                let next_lease = PoolOpLease::successor(
                                    current.target.op_lease.as_ref(),
                                    req.op_id.clone(),
                                    PoolOpKind::DrainPool,
                                    req.owner_member.clone(),
                                    req.now_ms,
                                )
                                .ok_or(WarmPoolV2StoreError::Invalid("admin_drain_lease"))?;
                                let mut extra_set = doc! {
                                    "status": WarmPoolStatus::Draining.as_str(),
                                    "target_replicas": 0_i64,
                                    "retire_eligible_after_ms": req.now_ms,
                                    "updated_at_ms": req.now_ms,
                                };
                                if let Some(pending) = &pending_settlement {
                                    extra_set.insert(
                                        "pending_admin_settlement",
                                        encode_serde(pending, "pending_admin_settlement")?,
                                    );
                                }
                                let (outcome, _) = install_monotonic_pool_lease(
                                    &self.targets,
                                    tx,
                                    &current,
                                    next_lease,
                                    extra_set,
                                    true,
                                )
                                .await?;
                                match outcome {
                                    PreemptionOutcome::Applied { .. } => {}
                                    PreemptionOutcome::StaleFence => {
                                        return Err(WarmPoolV2StoreError::StaleFence);
                                    }
                                    PreemptionOutcome::Superseded => {
                                        return Err(WarmPoolV2StoreError::Superseded);
                                    }
                                }
                                let updated = decode_target(
                                    &self
                                        .targets
                                        .find_one(doc! { "_id": &req.pool_id })
                                        .session(&mut *tx)
                                        .await?
                                        .ok_or(WarmPoolV2StoreError::NotFound)?,
                                )?;
                                (updated, None)
                            }
                            WarmPoolAdmissionDecision::Idempotent202 => (current, None),
                            WarmPoolAdmissionDecision::Idempotent200 => {
                                let outcome = AdminSettledOutcome {
                                    pool_id: current.target.pool_id.clone(),
                                    status_code: 200,
                                    status: current.target.status,
                                    target_replicas: current.target.target_replicas,
                                    settled_at_ms: req.now_ms,
                                };
                                (current, Some(outcome))
                            }
                            _ => {
                                return Ok(AdminAdmitOutcome::PoolNotWritable {
                                    status: current.target.status,
                                });
                            }
                        }
                    }
                };

                // 3. Persist operation_claims ledger row atomically in the same transaction (if keyed).
                if let Some(id_doc) = id_ref {
                    insert_admin_claim_in_session(
                        &self.operation_claims,
                        tx,
                        id_doc,
                        req,
                        fp_ref,
                        digest_ref,
                        immediate_settled.as_ref(),
                    )
                    .await?;
                }

                match immediate_settled {
                    Some(outcome) => Ok(AdminAdmitOutcome::SettledReplay { target, outcome }),
                    None => Ok(AdminAdmitOutcome::Accepted {
                        target,
                        is_replay: false,
                    }),
                }
            })
        })
        .await
    }

    async fn apply_resize_in_session(
        &self,
        tx: &mut ClientSession,
        req: &AdminPoolWriteRequest,
        current: &WarmPoolTargetDoc,
        target_replicas: u32,
        pending: Option<&PendingAdminSettlement>,
    ) -> Result<Option<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        let mut state = WarmPoolAdmissionState::new(current.target.status, current.target.mode);
        state.active_claims = current.target.active_claims;
        if admit(state, WarmPoolAdmissionRequest::Resize { target_replicas })
            != WarmPoolAdmissionDecision::Admit
        {
            return Ok(None);
        }
        let next_lease = PoolOpLease::successor(
            current.target.op_lease.as_ref(),
            req.op_id.clone(),
            PoolOpKind::ResizePool,
            req.owner_member.clone(),
            req.now_ms,
        )
        .ok_or(WarmPoolV2StoreError::Invalid("admin_resize_lease"))?;
        // The successor's fence supersedes the predecessor's reconcile, so its
        // failure no longer describes this target; only a failure recorded
        // under the new fence makes the pool unavailable again.
        let mut extra_set = doc! {
            "target_replicas": i64::from(target_replicas),
            "operator_replicas": i64::from(target_replicas),
            "last_error": Bson::Null,
            "updated_at_ms": req.now_ms,
        };
        if let Some(pending) = pending {
            extra_set.insert(
                "pending_admin_settlement",
                encode_serde(pending, "pending_admin_settlement")?,
            );
        }
        let (outcome, _) =
            install_monotonic_pool_lease(&self.targets, tx, current, next_lease, extra_set, true)
                .await?;
        match outcome {
            PreemptionOutcome::Applied { .. } => {}
            PreemptionOutcome::StaleFence => return Err(WarmPoolV2StoreError::StaleFence),
            PreemptionOutcome::Superseded => return Err(WarmPoolV2StoreError::Superseded),
        }

        // Propagate operator replica override to lane_releases when resizing the active lane default.
        if current.target.mode == WarmPoolMode::LaneDefault {
            let _ = self
                .lane_releases
                .update_one(
                    doc! {
                        "_id": current.target.lane().as_str(),
                        "active_default_pool_id": &req.pool_id,
                    },
                    doc! {
                        "$set": {
                            "active_operator_replicas": i64::from(target_replicas),
                            "updated_at_ms": req.now_ms,
                        }
                    },
                )
                .session(&mut *tx)
                .await?;
        }

        let updated = decode_target(
            &self
                .targets
                .find_one(doc! { "_id": &req.pool_id })
                .session(&mut *tx)
                .await?
                .ok_or(WarmPoolV2StoreError::NotFound)?,
        )?;
        Ok(Some(updated))
    }
}

enum ExistingResizeOutcome {
    Updated(Box<WarmPoolTargetDoc>),
    NotFound,
    RevisionConflict,
    NotWritable(WarmPoolStatus),
}

impl MongoWarmPoolV2Store {
    async fn admit_existing_target_resize(
        &self,
        tx: &mut ClientSession,
        req: &AdminPoolWriteRequest,
        override_replicas: Option<u32>,
        pending: Option<&PendingAdminSettlement>,
    ) -> Result<ExistingResizeOutcome, WarmPoolV2StoreError> {
        let Some(raw) = self
            .targets
            .find_one(doc! { "_id": &req.pool_id })
            .session(&mut *tx)
            .await?
        else {
            return Ok(ExistingResizeOutcome::NotFound);
        };
        let current = decode_target(&raw)?;
        if req
            .expected_revision
            .is_some_and(|rev| current.revision != rev)
        {
            return Ok(ExistingResizeOutcome::RevisionConflict);
        }
        let replicas = override_replicas.unwrap_or(current.target.target_replicas);
        match self
            .apply_resize_in_session(tx, req, &current, replicas, pending)
            .await?
        {
            Some(updated) => Ok(ExistingResizeOutcome::Updated(Box::new(updated))),
            None => Ok(ExistingResizeOutcome::NotWritable(current.target.status)),
        }
    }

    async fn is_sole_active_lane_default_in_session(
        &self,
        tx: &mut ClientSession,
        current: &WarmPoolTargetDoc,
    ) -> Result<bool, WarmPoolV2StoreError> {
        if current.target.mode != WarmPoolMode::LaneDefault
            || current.target.status != WarmPoolStatus::Active
        {
            return Ok(false);
        }
        let Some(raw) = self
            .lane_releases
            .find_one(doc! { "_id": current.target.lane().as_str() })
            .session(&mut *tx)
            .await?
        else {
            return Ok(false);
        };
        let lane = decode_lane_release(&raw)?;
        Ok(lane.release.active_default_pool_id.as_deref() == Some(current.target.pool_id.as_str()))
    }
}
