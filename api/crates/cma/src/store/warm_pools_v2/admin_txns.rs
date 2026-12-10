//! Admin warm-pool 3-state idempotency admission reusing `operation_claims`.
//!
//! Per PE Confirmation #4, zero 4th Mongo collection is introduced: admin write
//! admission and settled replay receipts share the existing `operation_claims`
//! collection and its `operation_outcome_expiry` TTL index.

use cma_am_mongo_primitives::guarded::PreemptionOutcome;
use layer2_core::warm_pool::{
    admit, WarmPoolAdmissionDecision, WarmPoolAdmissionRequest, WarmPoolAdmissionState,
    WarmPoolMode, WarmPoolStatus,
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
        decode_lane_release, decode_opt_serde, decode_target, encode_serde, AdminSettledOutcome,
        PendingAdminSettlement,
    },
    lease_ops::clear_pool_lease_and_advance_fence,
    AdminAdmitOutcome, AdminOpSettlementKey, AdminPoolWriteKind, AdminPoolWriteRequest,
    MongoWarmPoolV2Store, WarmPoolTargetDoc, WarmPoolV2StoreError,
};

impl MongoWarmPoolV2Store {
    pub(super) async fn tx_admin_admit_pool_op_impl(
        &self,
        req: &AdminPoolWriteRequest,
        ready: &crate::store::warm_pools_v2::types::PoolReadyCount<'_>,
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
                        let disabled_pool = decode_opt_serde(&existing, "disabled_pool")?;
                        let target = match existing.get("selected_target") {
                            Some(Bson::Document(snapshot)) => decode_target(snapshot)?,
                            Some(_) => {
                                return Err(WarmPoolV2StoreError::Invalid("selected_target"))
                            }
                            None => {
                                let pool_id = existing.get_str("pool_id").map_err(|_| {
                                    WarmPoolV2StoreError::Invalid("admin receipt pool_id")
                                })?;
                                let raw = self
                                    .targets
                                    .find_one(doc! {"_id":pool_id})
                                    .session(&mut *tx)
                                    .await?
                                    .ok_or(WarmPoolV2StoreError::NotFound)?;
                                decode_target(&raw)?
                            }
                        };
                        if let Some(Bson::Binary(bin)) = existing.get("outcome") {
                            let outcome: AdminSettledOutcome = serde_json::from_slice(&bin.bytes)
                                .map_err(|_| {
                                WarmPoolV2StoreError::Invalid("operation_claim.outcome")
                            })?;
                            return Ok(AdminAdmitOutcome::SettledReplay {
                                target,
                                outcome,
                                disabled_pool,
                            });
                        }
                        return Ok(AdminAdmitOutcome::Accepted {
                            target,
                            is_replay: true,
                            disabled_pool,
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
                let mut disabled_pool = None;
                let (target, immediate_settled) = match &req.kind {
                    AdminPoolWriteKind::Create { .. } => match self
                        .create_selected(tx, req, pending_settlement.as_ref(), ready)
                        .await?
                    {
                        Ok((row, previous)) => {
                            disabled_pool = previous;
                            (row, None)
                        }
                        Err(refusal) => return Ok(refusal),
                    },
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
                                let pending_bson = match &pending_settlement {
                                    Some(pending) => Bson::Document(encode_serde(
                                        pending,
                                        "pending_admin_settlement",
                                    )?),
                                    None => Bson::Null,
                                };
                                let extra_set = doc! {
                                    "status": WarmPoolStatus::Draining.as_str(),
                                    "target_replicas": 0_i64,
                                    "retire_eligible_after_ms": req.now_ms,
                                    "reconcile_requested": false,
                                    "pending_admin_settlement": pending_bson,
                                    "updated_at_ms": req.now_ms,
                                };
                                let outcome = clear_pool_lease_and_advance_fence(
                                    &self.targets,
                                    tx,
                                    &current,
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
                        matches!(req.kind, AdminPoolWriteKind::Create { .. }).then_some(&target),
                        disabled_pool.as_ref(),
                    )
                    .await?;
                }

                match immediate_settled {
                    Some(outcome) => Ok(AdminAdmitOutcome::SettledReplay {
                        target,
                        outcome,
                        disabled_pool,
                    }),
                    None => Ok(AdminAdmitOutcome::Accepted {
                        target,
                        is_replay: false,
                        disabled_pool,
                    }),
                }
            })
        })
        .await
    }

    pub(super) async fn apply_resize_in_session(
        &self,
        tx: &mut ClientSession,
        req: &AdminPoolWriteRequest,
        current: &WarmPoolTargetDoc,
        target_replicas: u32,
        pending: Option<&PendingAdminSettlement>,
        selection_seq: Option<u64>,
    ) -> Result<Option<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        let mut updated = current.clone();
        if let Some(seq) = selection_seq {
            updated.target.mode = WarmPoolMode::LaneDefault;
            updated.target.release_seq = seq;
            updated.target.idle_ttl_ms = None;
        }
        let mut state = WarmPoolAdmissionState::new(current.target.status, updated.target.mode);
        state.active_claims = current.target.active_claims;
        if admit(state, WarmPoolAdmissionRequest::Resize { target_replicas })
            != WarmPoolAdmissionDecision::Admit
        {
            return Ok(None);
        }
        // Advancing the monotonic fence supersedes any predecessor reconcile, so its
        // failure no longer describes this target; only a failure recorded under the
        // shard owner's successor lease makes the pool unavailable again.
        let pending_bson = match pending {
            Some(pending) => Bson::Document(encode_serde(pending, "pending_admin_settlement")?),
            None => Bson::Null,
        };
        let mut extra_set = doc! {
            "target_replicas": i64::from(target_replicas),
            "operator_replicas": i64::from(target_replicas),
            "last_error": Bson::Null,
            "reconcile_requested": true,
            "pending_admin_settlement": pending_bson,
            "updated_at_ms": req.now_ms,
        };
        if let Some(seq) = selection_seq {
            extra_set.insert("mode", updated.target.mode.as_str());
            extra_set.insert(
                "release_seq",
                super::documents::signed_u64(seq, "release_seq")?,
            );
            extra_set.insert("idle_ttl_ms", Bson::Null);
        }
        let outcome =
            clear_pool_lease_and_advance_fence(&self.targets, tx, current, extra_set, true).await?;
        let next_fence = match outcome {
            PreemptionOutcome::Applied { fence } => fence,
            PreemptionOutcome::StaleFence => return Err(WarmPoolV2StoreError::StaleFence),
            PreemptionOutcome::Superseded => return Err(WarmPoolV2StoreError::Superseded),
        };

        // This fence supersedes the previous request. Its worker can no longer settle the
        // old key. Close the displaced receipt in the same transaction as the new write.
        if let Some(prior) = &current.pending_admin_settlement {
            let outcome = AdminSettledOutcome {
                pool_id: current.target.pool_id.clone(),
                status_code: prior.key.status_code,
                status: current.target.status,
                target_replicas: current.target.target_replicas,
                settled_at_ms: req.now_ms,
            };
            super::admin_ledger::settle_admin_idempotency_in_session(
                &self.operation_claims,
                tx,
                &prior.key,
                &outcome,
                req.now_ms,
                Some(&req.op_id),
            )
            .await?;
        }
        updated.target.target_replicas = target_replicas;
        updated.target.operator_replicas = Some(target_replicas);
        updated.target.op_lease = None;
        updated.revision = current
            .revision
            .checked_add(1)
            .ok_or(WarmPoolV2StoreError::Invalid("revision"))?;
        updated.last_op_fence = next_fence;
        updated.reconcile_requested = true;
        updated.pending_admin_settlement = pending.cloned();
        updated.last_error = None;
        updated.updated_at_ms = req.now_ms;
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
        let resize_state = WarmPoolAdmissionState::new(current.target.status, current.target.mode);
        if admit(
            resize_state,
            WarmPoolAdmissionRequest::Resize {
                target_replicas: replicas,
            },
        ) != WarmPoolAdmissionDecision::Admit
        {
            return Ok(ExistingResizeOutcome::NotWritable(current.target.status));
        }
        if override_replicas.is_some()
            && matches!(
                current.target.status,
                WarmPoolStatus::Preparing | WarmPoolStatus::Active
            )
        {
            let lane = self.admin_lane(tx, current.target.lane()).await?;
            if lane.active_default_pool_id.as_deref() == Some(req.pool_id.as_str()) {
                if current.target.operator_replicas != Some(replicas) {
                    self.write_selection(
                        tx,
                        &lane,
                        &req.pool_id,
                        &current.image,
                        replicas,
                        req.now_ms,
                    )
                    .await?;
                }
            } else if replicas > 0 || current.target.mode != WarmPoolMode::OperatorCustom {
                return Ok(ExistingResizeOutcome::NotWritable(current.target.status));
            }
        }
        match self
            .apply_resize_in_session(tx, req, &current, replicas, pending, None)
            .await?
        {
            Some(updated) => Ok(ExistingResizeOutcome::Updated(Box::new(updated))),
            None => Err(WarmPoolV2StoreError::Superseded),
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
