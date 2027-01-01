//! Reconciler pool-target transactions: cold ensure, guarded transitions, observations, takeover, and reads.

use cma_am_mongo_primitives::guarded::{
    check_fence, lifecycle_admission_filter, transition_with_fence, transition_with_fence_where,
    FenceCheck, PreemptionOutcome, TransitionOutcome,
};
use cma_pools::{
    claim_cleanup_policy::pool_write_matched,
    reconcile_pool_policy::{plan_pool_status_write, PoolStatusWrite},
    target_operation::{
        cold_target_request_complete, cold_target_reusable, finished_request, observation_write,
        operation_names_complete, ColdTargetRequest, FinishedRequest,
    },
    warm_pool::{lease_fault, target_lease_step, TargetLeaseStep},
};
use futures_util::TryStreamExt as _;
use layer2_core::warm_pool::{
    pool_shard_id, PoolOpKind, PoolOpLease, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    DEFAULT_COLD_IDLE_TTL_MS,
};
use mongodb::bson::{doc, Bson, Document};

use super::{
    admin_ledger::settle_admin_idempotency_in_session,
    documents::{decode_target, encode_serde, encode_target, signed_u64, AdminSettledOutcome},
    lease_ops::{install_monotonic_pool_lease, renew_pool_lease_in_place},
    EnsureColdTargetInput, MongoWarmPoolV2Store, OpLeaseTakeoverOutcome, PoolStatusTransitionInput,
    ReconcileObservation, WarmPoolTargetDoc, WarmPoolV2StoreError,
};

impl MongoWarmPoolV2Store {
    // formal: blocked — Use the stored on-demand target again, or write a new one with its first lease. | mongodb::ClientSession | cma_pools::target_operation::cold_target_request_complete and cold_target_reusable decide. The fields of a new target are fixed. | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
    pub(super) async fn tx_ensure_on_demand_cold_target_impl(
        &self,
        input: &EnsureColdTargetInput,
    ) -> Result<WarmPoolTargetDoc, WarmPoolV2StoreError> {
        if !cold_target_request_complete(&ColdTargetRequest {
            pool: &input.pool_id,
            image: &input.image,
            operation: &input.op_id,
            owner: &input.owner_member,
            idle_ttl_ms: input.idle_ttl_ms,
        }) {
            return Err(WarmPoolV2StoreError::Invalid("ensure_cold_target_input"));
        }

        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                if let Some(existing_raw) = self
                    .targets
                    .find_one(doc! { "_id": &input.pool_id })
                    .session(&mut *tx)
                    .await?
                {
                    let existing = decode_target(&existing_raw)?;
                    let status = existing.target.status;
                    return if cold_target_reusable(status) {
                        Ok(existing)
                    } else {
                        Err(WarmPoolV2StoreError::NotWritable { status })
                    };
                }

                let lease = PoolOpLease::successor(
                    None,
                    input.op_id.clone(),
                    PoolOpKind::EnsureColdPool,
                    input.owner_member.clone(),
                    input.now_ms,
                )
                .ok_or(WarmPoolV2StoreError::Invalid("cold_pool_op_lease"))?;
                let lease_fence = lease.op_fence;
                let row = WarmPoolTargetDoc {
                    target: WarmPoolTarget {
                        pool_id: input.pool_id.clone(),
                        shard_id: pool_shard_id(&input.pool_id),
                        lane_machine: input.lane.is_machine(),
                        mode: WarmPoolMode::OnDemandCold,
                        status: WarmPoolStatus::Preparing,
                        isolation_profile_sha256: input.isolation_profile_sha256.clone(),
                        target_replicas: 0,
                        operator_replicas: None,
                        active_claims: 0,
                        release_seq: 0,
                        retire_eligible_after_ms: None,
                        last_detached_at_ms: input.now_ms,
                        idle_ttl_ms: Some(input.idle_ttl_ms.unwrap_or(DEFAULT_COLD_IDLE_TTL_MS)),
                        op_lease: Some(lease),
                    },
                    image: input.image.clone(),
                    configuration: input.configuration.clone(),
                    binding: None,
                    revision: 1,
                    last_op_fence: lease_fence,
                    reconcile_requested: false,
                    pending_admin_settlement: None,
                    observed_ready_replicas: 0,
                    observed_spec_replicas: 0,
                    last_reconciled_at_ms: None,
                    last_error: None,
                    created_at_ms: input.now_ms,
                    updated_at_ms: input.now_ms,
                };
                let encoded = encode_target(&row)?;
                self.targets.insert_one(encoded).session(&mut *tx).await?;
                Ok(row)
            })
        })
        .await
    }

    // formal: blocked — Write one status edge with the guards and fields its plan names. | mongodb::ClientSession | cma_pools::reconcile_pool_policy::plan_pool_status_write decides, and every write kind has its own arm. | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
    pub(super) async fn tx_transition_pool_status_impl(
        &self,
        input: &PoolStatusTransitionInput,
    ) -> Result<TransitionOutcome, WarmPoolV2StoreError> {
        if input.pool_id.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("pool_id"));
        }

        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                let raw = self
                    .targets
                    .find_one(doc! { "_id": &input.pool_id })
                    .session(&mut *tx)
                    .await?
                    .ok_or(WarmPoolV2StoreError::NotFound)?;
                let current = decode_target(&raw)?;
                let Some(plan) = plan_pool_status_write(
                    &current.target,
                    current.revision,
                    input.expected_revision,
                    input.from,
                    input.to,
                    input.expected_fence,
                    current.last_op_fence,
                )?
                else {
                    return Ok(TransitionOutcome::Superseded);
                };

                // Historical documents can omit revision; decode_target reads them as revision one.
                let mut predicate =
                    doc! { "revision": raw.get("revision").cloned().unwrap_or(Bson::Null) };
                if plan.require_no_claims {
                    predicate.insert("active_claims", 0_i64);
                }
                // Removal waits until no admitted provider reconcile is recorded.
                if plan.require_no_permit {
                    predicate.insert(cma_pools::MUTATION_PERMIT_FIELD, doc! { "$exists": false });
                }
                let mut set_doc = doc! {
                    "revision": super::documents::next_revision(input.expected_revision)?,
                    "status": input.to.as_str(),
                    "updated_at_ms": input.now_ms,
                };
                if let Some(eligible_after) = input.retire_eligible_after_ms {
                    set_doc.insert("retire_eligible_after_ms", eligible_after);
                }
                if plan.clear_replicas {
                    set_doc.insert("target_replicas", 0_i64);
                }
                let update = doc! { "$set": set_doc };

                match plan.write {
                    PoolStatusWrite::Retire {
                        held_fence: fence,
                        durable_fence,
                    } => {
                        let filter = lifecycle_admission_filter(
                            &input.pool_id,
                            Some(fence),
                            input.from.as_str(),
                            predicate,
                        )?;
                        let mut retired_update = update;
                        if let Ok(set_fields) = retired_update.get_document_mut("$set") {
                            set_fields.insert("op_lease", Bson::Null);
                            set_fields.insert("reconcile_requested", false);
                            set_fields.insert(
                                "last_op_fence",
                                signed_u64(durable_fence, "last_op_fence")?,
                            );
                        }
                        let res = self
                            .targets
                            .update_one(filter, retired_update)
                            .session(&mut *tx)
                            .await?;
                        if pool_write_matched(res.matched_count) {
                            return Ok(TransitionOutcome::Applied);
                        }
                        let fence = check_fence(&self.targets, tx, &input.pool_id, fence).await?;
                        Ok(lost_write(fence))
                    }
                    PoolStatusWrite::Fenced(fence) => Ok(transition_with_fence_where(
                        &self.targets,
                        tx,
                        &input.pool_id,
                        fence,
                        input.from.as_str(),
                        predicate,
                        update,
                    )
                    .await?),
                    PoolStatusWrite::Unfenced {
                        fence_lane_activation,
                    } => {
                        let filter = lifecycle_admission_filter(
                            &input.pool_id,
                            None,
                            input.from.as_str(),
                            predicate,
                        )?;
                        let res = self
                            .targets
                            .update_one(filter, update)
                            .session(&mut *tx)
                            .await?;
                        if !pool_write_matched(res.matched_count) {
                            return Ok(TransitionOutcome::Superseded);
                        }
                        if fence_lane_activation {
                            self.fence_activation(tx, &current.target, input.expected_selected)
                                .await?;
                        }
                        Ok(TransitionOutcome::Applied)
                    }
                }
            })
        })
        .await
    }

    // formal: blocked — Write one observation under its fence and finish the request that the rule names. | mongodb::ClientSession | cma_pools::target_operation::observation_write and finished_request decide. | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
    pub(super) async fn tx_record_reconcile_observation_impl(
        &self,
        pool_id: &str,
        expected_fence: u64,
        expected_status: WarmPoolStatus,
        observation: &ReconcileObservation,
    ) -> Result<TransitionOutcome, WarmPoolV2StoreError> {
        if pool_id.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("pool_id"));
        }

        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                let Some(current_raw) = self
                    .targets
                    .find_one(doc! { "_id": pool_id })
                    .session(&mut *tx)
                    .await?
                else {
                    return Ok(TransitionOutcome::Superseded);
                };
                let current = decode_target(&current_raw)?;
                let write = observation_write(
                    observation.last_error.is_some(),
                    observation.clear_op_lease_on_success,
                    expected_status,
                );

                let mut set_doc = doc! {
                    "observed_ready_replicas": i64::from(observation.observed_ready_replicas),
                    "observed_spec_replicas": i64::from(observation.observed_spec_replicas),
                    "last_reconciled_at_ms": observation.now_ms,
                    "last_error": observation
                        .last_error
                        .as_deref()
                        .map(Bson::from)
                        .unwrap_or(Bson::Null),
                    "updated_at_ms": observation.now_ms,
                };
                if let Some(binding) = &observation.binding {
                    set_doc.insert("binding", encode_serde(binding, "binding")?);
                }

                let outcome = if write.ends_lease {
                    let max_fence = current.last_op_fence.max(expected_fence);
                    set_doc.insert("op_lease", Bson::Null);
                    set_doc.insert("last_op_fence", signed_u64(max_fence, "last_op_fence")?);
                    set_doc.insert("reconcile_requested", false);
                    set_doc.insert("pending_admin_settlement", Bson::Null);
                    let filter = lifecycle_admission_filter(
                        pool_id,
                        Some(expected_fence),
                        expected_status.as_str(),
                        Document::new(),
                    )?;
                    let mut update = doc! { "$set": set_doc };
                    if write.advances_revision {
                        update.insert("$inc", doc! { "revision": 1_i64 });
                    }
                    let res = self
                        .targets
                        .update_one(filter, update)
                        .session(&mut *tx)
                        .await?;
                    if pool_write_matched(res.matched_count) {
                        TransitionOutcome::Applied
                    } else {
                        lost_write(check_fence(&self.targets, tx, pool_id, expected_fence).await?)
                    }
                } else {
                    transition_with_fence(
                        &self.targets,
                        tx,
                        pool_id,
                        expected_fence,
                        expected_status.as_str(),
                        doc! { "$set": set_doc },
                    )
                    .await?
                };

                let lease = current.target.op_lease.as_ref();
                let stored = current.pending_admin_settlement.as_ref();
                let finished = finished_request(
                    outcome == TransitionOutcome::Applied,
                    observation.settle_admin_op.is_some(),
                    write.ends_lease,
                    lease.map(|lease| lease.op_id.as_str()),
                    stored.map(|stored| stored.op_id.as_str()),
                );
                let settled_key = match finished {
                    FinishedRequest::Named => observation.settle_admin_op.as_ref(),
                    FinishedRequest::Stored => stored.map(|stored| &stored.key),
                    FinishedRequest::None => None,
                };
                if let Some(settle) = settled_key {
                    let settled = AdminSettledOutcome {
                        pool_id: current.target.pool_id,
                        status_code: settle.status_code,
                        status: current.target.status,
                        target_replicas: current.target.target_replicas,
                        settled_at_ms: observation.now_ms,
                    };
                    settle_admin_idempotency_in_session(
                        &self.operation_claims,
                        tx,
                        settle,
                        &settled,
                        observation.now_ms,
                        None,
                    )
                    .await?;
                }
                Ok(outcome)
            })
        })
        .await
    }

    // formal: blocked — Read the target and install the lease that the rule gives. | mongodb::ClientSession | cma_pools::warm_pool::target_lease_step decides, and every answer has its own arm. | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
    pub(super) async fn tx_reacquire_or_takeover_pool_op_impl(
        &self,
        pool_id: &str,
        op_id: &str,
        op_kind: PoolOpKind,
        owner_member: &str,
        now_ms: i64,
    ) -> Result<OpLeaseTakeoverOutcome, WarmPoolV2StoreError> {
        if !operation_names_complete(pool_id, op_id, owner_member) {
            return Err(WarmPoolV2StoreError::Invalid("pool_op_takeover_input"));
        }

        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                let Some(raw) = self
                    .targets
                    .find_one(doc! { "_id": pool_id })
                    .session(&mut *tx)
                    .await?
                else {
                    return Ok(OpLeaseTakeoverOutcome::StaleOrTerminal);
                };
                let doc = decode_target(&raw)?;
                let next_lease = match target_lease_step(
                    doc.target.status,
                    doc.target.op_lease.as_ref(),
                    op_id.to_owned(),
                    op_kind,
                    owner_member.to_owned(),
                    now_ms,
                ) {
                    TargetLeaseStep::Ended => return Ok(OpLeaseTakeoverOutcome::StaleOrTerminal),
                    TargetLeaseStep::Held => return Ok(OpLeaseTakeoverOutcome::NotDue),
                    TargetLeaseStep::Renew(renewed) => {
                        let ok =
                            renew_pool_lease_in_place(&self.targets, tx, &doc, &renewed, now_ms)
                                .await?;
                        return Ok(if ok {
                            OpLeaseTakeoverOutcome::Acquired { lease: renewed }
                        } else {
                            OpLeaseTakeoverOutcome::StaleOrTerminal
                        });
                    }
                    TargetLeaseStep::Keep(lease) => {
                        return Ok(OpLeaseTakeoverOutcome::Acquired {
                            lease: lease.clone(),
                        })
                    }
                    TargetLeaseStep::Install(lease) => lease,
                    TargetLeaseStep::Impossible(fault) => {
                        return Err(WarmPoolV2StoreError::Invalid(lease_fault(fault)))
                    }
                };

                let (outcome, applied) = install_monotonic_pool_lease(
                    &self.targets,
                    tx,
                    &doc,
                    next_lease,
                    doc! { "updated_at_ms": now_ms },
                    false,
                )
                .await?;
                Ok(match outcome {
                    PreemptionOutcome::Applied { .. } => {
                        OpLeaseTakeoverOutcome::Acquired { lease: applied }
                    }
                    PreemptionOutcome::StaleFence | PreemptionOutcome::Superseded => {
                        OpLeaseTakeoverOutcome::StaleOrTerminal
                    }
                })
            })
        })
        .await
    }

    // formal: blocked — Decode the owned live targets in cursor order. | mongodb::Cursor and tokio::task::yield_now | target_scan_should_yield fixes the yield cadence. | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
    pub(super) async fn list_owned_non_retired_targets_impl(
        &self,
        shards: &[u16],
    ) -> Result<Vec<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        if shards.is_empty() {
            return Ok(Vec::new());
        }
        let mut cursor = self.pools.native_targets_for_shards(shards).await?;
        let mut rows = Vec::new();
        while let Some(doc) = cursor.try_next().await? {
            rows.push(decode_target(&doc)?);
            if cma_pools::target_scan_should_yield(rows.len()) {
                tokio::task::yield_now().await;
            }
        }
        Ok(rows)
    }

    // formal: no decision — Forward the pool ID and decode the optional result.
    pub(super) async fn get_target_impl(
        &self,
        pool_id: &str,
    ) -> Result<Option<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        let raw = self.pools.native_target(pool_id).await?;
        raw.as_ref().map(decode_target).transpose()
    }
}

/// Which status a write has that matched no row, after its fence was read again.
// formal: blocked — Keep a stale fence apart from a lost row. | cma_am_mongo_primitives::guarded::{FenceCheck, TransitionOutcome} | exhaustive match | store::warm_pools_v2::reconcile_txns::tests::a_lost_write_names_a_stale_fence
fn lost_write(check: FenceCheck) -> TransitionOutcome {
    match check {
        FenceCheck::StaleFence => TransitionOutcome::StaleFence,
        FenceCheck::Current | FenceCheck::Superseded => TransitionOutcome::Superseded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_write_names_a_stale_fence() {
        for (check, outcome) in [
            (FenceCheck::Current, TransitionOutcome::Superseded),
            (FenceCheck::Superseded, TransitionOutcome::Superseded),
            (FenceCheck::StaleFence, TransitionOutcome::StaleFence),
        ] {
            assert_eq!(lost_write(check), outcome);
        }
    }
}
