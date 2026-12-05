//! Reconciler pool-target transactions: cold ensure, guarded transitions, observations, takeover, and reads.

use cma_am_mongo_primitives::guarded::{
    preempt_with_fence, transition_with_fence, transition_with_fence_where, PreemptionOutcome,
    TransitionOutcome,
};
use futures_util::TryStreamExt as _;
use layer2_core::{
    sandbox::lifecycle::OpExecPhase,
    warm_pool::{
        pool_shard_id, validate_status_transition, PoolOpKind, PoolOpLease, WarmPoolLane,
        WarmPoolMode, WarmPoolStatus, WarmPoolTarget, DEFAULT_COLD_IDLE_TTL_MS,
    },
};
use mongodb::bson::{doc, Bson, Document};

use super::{
    admin_ledger::settle_admin_idempotency_in_session,
    documents::{decode_target, encode_preempt_lease_template, encode_target, AdminSettledOutcome},
    EnsureColdTargetInput, MongoWarmPoolV2Store, OpLeaseTakeoverOutcome,
    PoolStatusTransitionInput, ReconcileObservation, WarmPoolTargetDoc, WarmPoolV2StoreError,
};

const NON_RETIRED_STATUSES: [&str; 4] = ["preparing", "active", "draining", "removing"];

impl MongoWarmPoolV2Store {
    pub(super) async fn tx_ensure_on_demand_cold_target_impl(
        &self,
        input: &EnsureColdTargetInput,
    ) -> Result<WarmPoolTargetDoc, WarmPoolV2StoreError> {
        if input.pool_id.is_empty()
            || input.image.trim().is_empty()
            || input.op_id.is_empty()
            || input.owner_member.is_empty()
            || input.idle_ttl_ms.is_some_and(|ttl| ttl < 0)
        {
            return Err(WarmPoolV2StoreError::Invalid("ensure_cold_target_input"));
        }

        self.run_snapshot_tx(|tx| {
            Box::pin(async move {
                if let Some(existing_raw) = self
                    .targets
                    .find_one(doc! { "_id": &input.pool_id })
                    .session(&mut *tx)
                    .await?
                {
                    let existing = decode_target(&existing_raw)?;
                    return match existing.target.status {
                        WarmPoolStatus::Preparing | WarmPoolStatus::Active => Ok(existing),
                        other => Err(WarmPoolV2StoreError::NotWritable { status: other }),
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

    pub(super) async fn tx_transition_pool_status_impl(
        &self,
        input: &PoolStatusTransitionInput,
    ) -> Result<TransitionOutcome, WarmPoolV2StoreError> {
        if input.pool_id.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("pool_id"));
        }

        self.run_snapshot_tx(|tx| {
            Box::pin(async move {
                let raw = self
                    .targets
                    .find_one(doc! { "_id": &input.pool_id })
                    .session(&mut *tx)
                    .await?
                    .ok_or(WarmPoolV2StoreError::NotFound)?;
                let current = decode_target(&raw)?;
                if current.target.status != input.from {
                    return Ok(TransitionOutcome::Superseded);
                }
                validate_status_transition(
                    input.from,
                    input.to,
                    current.target.active_claims,
                )?;

                let predicate = if input.to.requires_zero_active_claims() {
                    doc! { "active_claims": 0_i64 }
                } else {
                    Document::new()
                };
                let mut set_doc = doc! {
                    "status": input.to.as_str(),
                    "updated_at_ms": input.now_ms,
                };
                if let Some(eligible_after) = input.retire_eligible_after_ms {
                    set_doc.insert("retire_eligible_after_ms", eligible_after);
                }
                if matches!(
                    input.to,
                    WarmPoolStatus::Draining | WarmPoolStatus::Removing | WarmPoolStatus::Retired
                ) {
                    set_doc.insert("target_replicas", 0_i64);
                }

                Ok(transition_with_fence_where(
                    &self.targets,
                    tx,
                    &input.pool_id,
                    input.expected_fence,
                    input.from.as_str(),
                    predicate,
                    doc! { "$set": set_doc },
                )
                .await?)
            })
        })
        .await
    }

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

        self.run_snapshot_tx(|tx| {
            Box::pin(async move {
                let outcome = transition_with_fence(
                    &self.targets,
                    tx,
                    pool_id,
                    expected_fence,
                    expected_status.as_str(),
                    doc! {
                        "$set": {
                            "observed_ready_replicas": i64::from(observation.observed_ready_replicas),
                            "observed_spec_replicas": i64::from(observation.observed_spec_replicas),
                            "last_reconciled_at_ms": observation.now_ms,
                            "last_error": observation
                                .last_error
                                .as_deref()
                                .map(Bson::from)
                                .unwrap_or(Bson::Null),
                            "updated_at_ms": observation.now_ms,
                        }
                    },
                )
                .await?;
                if outcome == TransitionOutcome::Applied {
                    if let Some(settle) = &observation.settle_admin_op {
                        let updated_raw = self
                            .targets
                            .find_one(doc! { "_id": pool_id })
                            .session(&mut *tx)
                            .await?
                            .ok_or(WarmPoolV2StoreError::NotFound)?;
                        let updated = decode_target(&updated_raw)?;
                        let settled = AdminSettledOutcome {
                            pool_id: updated.target.pool_id,
                            status_code: settle.status_code,
                            status: updated.target.status,
                            target_replicas: updated.target.target_replicas,
                            settled_at_ms: observation.now_ms,
                        };
                        settle_admin_idempotency_in_session(
                            &self.operation_claims,
                            tx,
                            settle,
                            &settled,
                            observation.now_ms,
                        )
                        .await?;
                    }
                }
                Ok(outcome)
            })
        })
        .await
    }

    pub(super) async fn tx_reacquire_or_takeover_pool_op_impl(
        &self,
        pool_id: &str,
        op_id: &str,
        op_kind: PoolOpKind,
        owner_member: &str,
        now_ms: i64,
    ) -> Result<OpLeaseTakeoverOutcome, WarmPoolV2StoreError> {
        if pool_id.is_empty() || op_id.is_empty() || owner_member.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("pool_op_takeover_input"));
        }

        self.run_snapshot_tx(|tx| {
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
                if doc.target.status.is_terminal() {
                    return Ok(OpLeaseTakeoverOutcome::StaleOrTerminal);
                }

                let next_lease = match doc.target.op_lease.as_ref() {
                    None => PoolOpLease::successor(
                        None,
                        op_id.to_owned(),
                        op_kind,
                        owner_member.to_owned(),
                        now_ms,
                    )
                    .ok_or(WarmPoolV2StoreError::Invalid("pool_op_successor"))?,
                    Some(incumbent) => {
                        if now_ms < incumbent.lease_until_ms
                            && incumbent.owner_member != owner_member
                        {
                            return Ok(OpLeaseTakeoverOutcome::NotDue);
                        }
                        if incumbent.op_id == op_id {
                            if incumbent.owner_member == owner_member {
                                if now_ms < incumbent.lease_until_ms {
                                    incumbent
                                        .renew(now_ms)
                                        .ok_or(WarmPoolV2StoreError::Invalid("pool_op_renew"))?
                                } else {
                                    incumbent
                                        .reacquire_expired(now_ms)
                                        .ok_or(WarmPoolV2StoreError::Invalid("pool_op_reacquire"))?
                                }
                            } else {
                                incumbent
                                    .take_over(owner_member.to_owned(), now_ms)
                                    .ok_or(WarmPoolV2StoreError::Invalid("pool_op_takeover"))?
                            }
                        } else {
                            PoolOpLease::successor(
                                Some(incumbent),
                                op_id.to_owned(),
                                op_kind,
                                owner_member.to_owned(),
                                now_ms,
                            )
                            .ok_or(WarmPoolV2StoreError::Invalid("pool_op_successor"))?
                        }
                    }
                };

                let same_op = doc
                    .target
                    .op_lease
                    .as_ref()
                    .is_some_and(|incumbent| incumbent.op_id == op_id);
                let admitted = same_op
                    .then(|| next_lease.originating_fence())
                    .or_else(|| {
                        (next_lease.originating_fence() != next_lease.op_fence)
                            .then_some(next_lease.originating_fence())
                    });
                let template = encode_preempt_lease_template(
                    &next_lease.op_id,
                    next_lease.op_kind,
                    &next_lease.owner_member,
                    admitted,
                    next_lease.lease_until_ms,
                    next_lease.deadline_at_ms,
                    OpExecPhase::Executing,
                )?;
                match preempt_with_fence(
                    &self.targets,
                    tx,
                    pool_id,
                    template,
                    doc! { "$set": { "updated_at_ms": now_ms } },
                )
                .await?
                {
                    PreemptionOutcome::Applied { fence } => {
                        let mut applied = next_lease;
                        applied.op_fence = fence;
                        Ok(OpLeaseTakeoverOutcome::Acquired { lease: applied })
                    }
                    PreemptionOutcome::StaleFence | PreemptionOutcome::Superseded => {
                        Ok(OpLeaseTakeoverOutcome::StaleOrTerminal)
                    }
                }
            })
        })
        .await
    }

    pub(super) async fn list_owned_non_retired_targets_impl(
        &self,
        shards: &[u16],
    ) -> Result<Vec<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        if shards.is_empty() {
            return Ok(Vec::new());
        }
        let shard_list: Vec<i64> = shards.iter().copied().map(i64::from).collect();
        let mut cursor = self
            .targets
            .find(doc! {
                "shard_id": { "$in": shard_list },
                "status": { "$in": NON_RETIRED_STATUSES },
            })
            .sort(doc! { "shard_id": 1, "status": 1, "_id": 1 })
            .await?;
        let mut rows = Vec::new();
        while let Some(doc) = cursor.try_next().await? {
            rows.push(decode_target(&doc)?);
        }
        Ok(rows)
    }

    pub(super) async fn get_target_impl(
        &self,
        pool_id: &str,
    ) -> Result<Option<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        let Some(raw) = self.targets.find_one(doc! { "_id": pool_id }).await? else {
            return Ok(None);
        };
        Ok(Some(decode_target(&raw)?))
    }

    pub(super) async fn list_targets_for_admin_impl(
        &self,
        lane: Option<WarmPoolLane>,
        include_retired: bool,
    ) -> Result<Vec<WarmPoolTargetDoc>, WarmPoolV2StoreError> {
        let mut filter = Document::new();
        if let Some(lane) = lane {
            filter.insert("lane_machine", lane.is_machine());
        }
        if !include_retired {
            filter.insert("status", doc! { "$in": NON_RETIRED_STATUSES });
        }
        let mut cursor = self
            .targets
            .find(filter)
            .sort(doc! { "lane_machine": 1, "release_seq": -1, "_id": 1 })
            .await?;
        let mut rows = Vec::new();
        while let Some(doc) = cursor.try_next().await? {
            rows.push(decode_target(&doc)?);
        }
        Ok(rows)
    }
}
