//! Admin warm-pool 3-state idempotency admission reusing `operation_claims`.
//!
//! Per PE Confirmation #4, zero 4th Mongo collection is introduced: admin write
//! admission and settled replay receipts share the existing `operation_claims`
//! collection and its `operation_outcome_expiry` TTL index.

use cma_am_mongo_primitives::guarded::PreemptionOutcome;
use cma_pools::operator_write::{
    operator_replay, operator_request_complete, resize_admitted, resize_selection, resize_start,
    OperatorReplay, OperatorRequest, ResizeSelection, ResizeStart, StoredSize,
};
use layer2_core::warm_pool::{WarmPoolAdmissionState, WarmPoolMode, WarmPoolStatus};
use mongodb::{
    bson::{doc, Bson},
    ClientSession,
};

use super::{
    admin_ledger::{
        admin_payload_digest, hex_to_32_bytes, insert_admin_claim_in_session, operation_claim_id,
    },
    documents::{
        decode_opt_serde, decode_target, encode_serde, AdminSettledOutcome, PendingAdminSettlement,
    },
    lease_ops::clear_pool_lease_and_advance_fence,
    AdminAdmitOutcome, AdminOpSettlementKey, AdminPoolWriteKind, AdminPoolWriteRequest,
    MongoWarmPoolV2Store, WarmPoolTargetDoc, WarmPoolV2StoreError,
};

impl MongoWarmPoolV2Store {
    // formal: blocked — Answer a repeated request, or write the change and its receipt in one transaction. | mongodb::ClientSession | cma_pools::operator_write::operator_request_complete and operator_replay decide. A receipt without a stored target reads the target by its ID. | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
    pub(super) async fn tx_admin_admit_pool_op_impl(
        &self,
        req: &AdminPoolWriteRequest,
        ready: &crate::store::warm_pools_v2::types::PoolReadyCount<'_>,
    ) -> Result<AdminAdmitOutcome, WarmPoolV2StoreError> {
        if !operator_request_complete(&OperatorRequest {
            subject: &req.subject,
            route: &req.route,
            key: req.idempotency_key.as_deref(),
            pool: &req.pool_id,
            operation: &req.op_id,
            owner: &req.owner_member,
        }) {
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
                        let outcome = match existing.get("outcome") {
                            Some(Bson::Binary(stored)) => Some(stored),
                            _ => None,
                        };
                        let replay = operator_replay(stored_digest, digest_ref, outcome.is_some());
                        if matches!(replay, OperatorReplay::OtherRequest) {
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
                        if let (OperatorReplay::Settled, Some(bin)) = (replay, outcome) {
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
                let target = match &req.kind {
                    AdminPoolWriteKind::Create { .. } => match self
                        .create_selected(tx, req, pending_settlement.as_ref(), ready)
                        .await?
                    {
                        Ok((row, previous)) => {
                            disabled_pool = previous;
                            row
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
                            ExistingResizeOutcome::Updated(doc) => *doc,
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
                        matches!(req.kind, AdminPoolWriteKind::Create { .. }).then_some(&target),
                        disabled_pool.as_ref(),
                    )
                    .await?;
                }

                Ok(AdminAdmitOutcome::Accepted {
                    target,
                    is_replay: false,
                    disabled_pool,
                })
            })
        })
        .await
    }

    // formal: blocked — Write a new size under the next fence and close the receipt that it displaces. | mongodb::ClientSession | cma_pools::operator_write::resize_admitted decides on the mode that the write stores. | store::warm_pools_v2::tests::release_admin_txn_tests::a_resize_successor_clears_its_predecessors_reconcile_failure_in_the_same_cas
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
        if !resize_admitted(state, target_replicas) {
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
        let next_fence = advanced_fence(outcome)?;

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

/// The fence that a lease takeover wrote, or the reason why it wrote nothing.
// formal: blocked — Give each refused takeover its own store error. | cma_am_mongo_primitives::guarded::PreemptionOutcome and the store error | exhaustive match | store::warm_pools_v2::admin_txns::tests::every_refused_takeover_keeps_its_own_error
pub(super) fn advanced_fence(outcome: PreemptionOutcome) -> Result<u64, WarmPoolV2StoreError> {
    match outcome {
        PreemptionOutcome::Applied { fence } => Ok(fence),
        PreemptionOutcome::StaleFence => Err(WarmPoolV2StoreError::StaleFence),
        PreemptionOutcome::Superseded => Err(WarmPoolV2StoreError::Superseded),
    }
}

enum ExistingResizeOutcome {
    Updated(Box<WarmPoolTargetDoc>),
    NotFound,
    RevisionConflict,
    NotWritable(WarmPoolStatus),
}

impl MongoWarmPoolV2Store {
    // formal: blocked — Read the target, and its lane if the rule asks for it, then write the size. | mongodb::ClientSession | cma_pools::operator_write::resize_start and resize_selection decide, and every answer has its own arm. | warm_pools_v2::tests::selectable_pool_tests::resizing_the_selected_pool_stamps_it_with_the_lane_sequence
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
        let stored = StoredSize {
            status: current.target.status,
            mode: current.target.mode,
            revision: current.revision,
            replicas: current.target.target_replicas,
        };
        let refused = ExistingResizeOutcome::NotWritable(current.target.status);
        let mut selection_seq = None;
        let replicas = match resize_start(stored, req.expected_revision, override_replicas) {
            ResizeStart::OtherRevision => return Ok(ExistingResizeOutcome::RevisionConflict),
            ResizeStart::NotWritable => return Ok(refused),
            ResizeStart::Write { replicas } => replicas,
            ResizeStart::AskLane { replicas } => {
                let lane = self.admin_lane(tx, current.target.lane()).await?;
                match resize_selection(
                    lane.active_default_pool_id.as_deref(),
                    &req.pool_id,
                    current.target.mode,
                    current.target.operator_replicas,
                    replicas,
                ) {
                    ResizeSelection::Publish => {
                        // The selected target carries the sequence its selection writes, as on create.
                        selection_seq = Some(
                            self.write_selection(
                                tx,
                                &lane,
                                &req.pool_id,
                                &current.image,
                                replicas,
                                req.now_ms,
                            )
                            .await?,
                        );
                    }
                    ResizeSelection::Keep => {}
                    ResizeSelection::NotWritable => return Ok(refused),
                }
                replicas
            }
        };
        match self
            .apply_resize_in_session(tx, req, &current, replicas, pending, selection_seq)
            .await?
        {
            Some(updated) => Ok(ExistingResizeOutcome::Updated(Box::new(updated))),
            None => Err(WarmPoolV2StoreError::Superseded),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refused_takeover_keeps_its_own_error() {
        for outcome in [
            PreemptionOutcome::Applied { fence: 7 },
            PreemptionOutcome::StaleFence,
            PreemptionOutcome::Superseded,
        ] {
            let answer = advanced_fence(outcome);
            match outcome {
                PreemptionOutcome::Applied { fence } => {
                    assert!(matches!(answer, Ok(written) if written == fence));
                }
                PreemptionOutcome::StaleFence => {
                    assert!(matches!(answer, Err(WarmPoolV2StoreError::StaleFence)));
                }
                PreemptionOutcome::Superseded => {
                    assert!(matches!(answer, Err(WarmPoolV2StoreError::Superseded)));
                }
            }
        }
    }
}
