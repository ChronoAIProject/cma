//! Transactional lane release candidate staging and atomic cutover promotion.

use cma_am_mongo_primitives::guarded::{
    lifecycle_admission_filter, preempt_with_fence, PreemptionOutcome,
};
use cma_pools::promotion_writes::{
    distinct_predecessor, observed_drain_status, plan_activation, plan_drain, plan_writes,
    valid_request, ActivationRefusal, PromotionWrite,
};
use cma_pools::warm_pool::{select_promotion_lease, PromotionLeaseAction, PromotionLeaseRefusal};
use layer2_core::{
    sandbox::lifecycle::OpExecPhase,
    warm_pool::{
        pool_shard_id, validate_status_transition, PoolOpKind, PoolOpLease, WarmPoolLane,
        WarmPoolMode, WarmPoolStatus, WarmPoolTarget, LANE_RELEASE_ACTIVE_STATUS,
        MAX_TARGET_REPLICAS,
    },
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::{UpdateOneModel, WriteModel},
};

use super::{
    documents::{
        decode_lane_release, decode_target, encode_candidate, encode_op_lease,
        encode_preempt_lease_template, encode_target, signed_u64, LaneReleaseDoc,
    },
    lease_ops::install_monotonic_pool_lease,
    LanePromotionOutcome, LaneStageOutcome, MongoWarmPoolV2Store, PromoteLaneCandidateInput,
    StageLaneCandidateInput, WarmPoolTargetDoc, WarmPoolV2StoreError,
};
use cma_core_store::process_evidence::{Stamp, TxnWindow};

impl MongoWarmPoolV2Store {
    pub(super) async fn tx_stage_lane_candidate_impl(
        &self,
        input: &StageLaneCandidateInput,
    ) -> Result<LaneStageOutcome, WarmPoolV2StoreError> {
        if input.pool_id.is_empty()
            || input.target_image.trim().is_empty()
            || input.op_id.is_empty()
            || input.owner_member.is_empty()
            || input.target_replicas > MAX_TARGET_REPLICAS
        {
            return Err(WarmPoolV2StoreError::Invalid("stage_lane_candidate_input"));
        }

        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                let raw_lane = self
                    .lane_releases
                    .find_one(doc! { "_id": input.lane.as_str() })
                    .session(&mut *tx)
                    .await?
                    .ok_or(WarmPoolV2StoreError::NotFound)?;
                let current_lane = decode_lane_release(&raw_lane)?;
                if let Some(expected_seq) = input.expected_release_seq {
                    if current_lane.release.release_seq != expected_seq
                        || current_lane.release.candidate.is_some()
                    {
                        return Err(WarmPoolV2StoreError::Conflict("lane_release_seq_moved"));
                    }
                }
                let (staged_release, preempted_pool_id) = current_lane
                    .release
                    .stage_candidate(
                        input.pool_id.clone(),
                        input.target_image.clone(),
                        input.now_ms,
                    )
                    .map_err(|_| WarmPoolV2StoreError::Invalid("stage_candidate"))?;
                let candidate = staged_release
                    .candidate
                    .as_ref()
                    .ok_or(WarmPoolV2StoreError::Invalid("staged_candidate"))?;
                let effective_replicas = current_lane
                    .release
                    .active_operator_replicas
                    .unwrap_or(input.target_replicas);
                let candidate_bson = encode_candidate(candidate, Some(effective_replicas))?;

                let budget_ms =
                    i64::try_from(PoolOpKind::PrepareCandidate.hard_deadline().as_millis())
                        .map_err(|_| WarmPoolV2StoreError::Invalid("prepare_deadline"))?;
                let lease_ms = i64::try_from(PoolOpLease::LEASE_DURATION.as_millis())
                    .map_err(|_| WarmPoolV2StoreError::Invalid("lease_duration"))?;
                let lane_lease_template = encode_preempt_lease_template(
                    &input.op_id,
                    PoolOpKind::PrepareCandidate,
                    &input.owner_member,
                    None,
                    input
                        .now_ms
                        .checked_add(lease_ms)
                        .ok_or(WarmPoolV2StoreError::Invalid("lease_until_ms"))?,
                    input
                        .now_ms
                        .checked_add(budget_ms)
                        .ok_or(WarmPoolV2StoreError::Invalid("deadline_at_ms"))?,
                    OpExecPhase::Executing,
                )?;
                match preempt_with_fence(
                    &self.lane_releases,
                    tx,
                    input.lane.as_str(),
                    lane_lease_template,
                    doc! {
                        "$set": {
                            "candidate": candidate_bson,
                            "updated_at_ms": input.now_ms,
                        }
                    },
                )
                .await?
                {
                    PreemptionOutcome::Applied { .. } => {}
                    PreemptionOutcome::StaleFence => return Err(WarmPoolV2StoreError::StaleFence),
                    PreemptionOutcome::Superseded => return Err(WarmPoolV2StoreError::Superseded),
                }

                // Preempt any superseded in-flight candidate pool into immediate Draining.
                if let Some(old_pool_id) = preempted_pool_id
                    .as_deref()
                    .filter(|old| *old != input.pool_id.as_str())
                {
                    if let Some(old_raw) = self
                        .targets
                        .find_one(doc! { "_id": old_pool_id })
                        .session(&mut *tx)
                        .await?
                    {
                        let old_doc = decode_target(&old_raw)?;
                        if old_doc.target.status == WarmPoolStatus::Preparing {
                            let drain_lease = PoolOpLease::successor(
                                old_doc.target.op_lease.as_ref(),
                                format!("preempt:{}", input.op_id),
                                PoolOpKind::DrainPool,
                                input.owner_member.clone(),
                                input.now_ms,
                            )
                            .ok_or(WarmPoolV2StoreError::Invalid("preempt_drain_lease"))?;
                            let _ = install_monotonic_pool_lease(
                                &self.targets,
                                tx,
                                &old_doc,
                                drain_lease,
                                doc! {
                                    "status": WarmPoolStatus::Draining.as_str(),
                                    "target_replicas": 0_i64,
                                    "retire_eligible_after_ms": input.now_ms,
                                    "updated_at_ms": input.now_ms,
                                },
                                true,
                            )
                            .await?;
                        }
                    }
                }

                // Refuse to revive a terminal tombstone, overwrite a draining/removing target,
                // or stage a generation occupied by an OnDemandCold/OperatorCustom/other-lane pool.
                if let Some(existing_raw) = self
                    .targets
                    .find_one(doc! { "_id": &input.pool_id })
                    .session(&mut *tx)
                    .await?
                {
                    let existing = decode_target(&existing_raw)?;
                    if existing.target.status.is_terminal()
                        || matches!(
                            existing.target.status,
                            WarmPoolStatus::Draining | WarmPoolStatus::Removing
                        )
                    {
                        return Err(WarmPoolV2StoreError::NotWritable {
                            status: existing.target.status,
                        });
                    }
                    if existing.target.mode != WarmPoolMode::LaneDefault
                        || existing.target.lane_machine != input.lane.is_machine()
                        || existing.image != input.target_image
                    {
                        return Err(WarmPoolV2StoreError::Conflict("target_mode_collision"));
                    }
                } else {
                    let target_lease = PoolOpLease::successor(
                        None,
                        input.op_id.clone(),
                        PoolOpKind::PrepareCandidate,
                        input.owner_member.clone(),
                        input.now_ms,
                    )
                    .ok_or(WarmPoolV2StoreError::Invalid("target_op_lease"))?;
                    let target_fence = target_lease.op_fence;
                    let target_doc = WarmPoolTargetDoc {
                        target: WarmPoolTarget {
                            pool_id: input.pool_id.clone(),
                            shard_id: pool_shard_id(&input.pool_id),
                            lane_machine: input.lane.is_machine(),
                            mode: WarmPoolMode::LaneDefault,
                            status: WarmPoolStatus::Preparing,
                            isolation_profile_sha256: input.isolation_profile_sha256.clone(),
                            target_replicas: effective_replicas,
                            operator_replicas: current_lane.release.active_operator_replicas,
                            active_claims: 0,
                            release_seq: candidate.release_seq,
                            retire_eligible_after_ms: None,
                            last_detached_at_ms: input.now_ms,
                            idle_ttl_ms: None,
                            op_lease: Some(target_lease),
                        },
                        image: input.target_image.clone(),
                        configuration: input.configuration.clone(),
                        binding: None,
                        revision: 1,
                        last_op_fence: target_fence,
                        reconcile_requested: false,
                        pending_admin_settlement: None,
                        observed_ready_replicas: 0,
                        observed_spec_replicas: 0,
                        last_reconciled_at_ms: None,
                        last_error: None,
                        created_at_ms: input.now_ms,
                        updated_at_ms: input.now_ms,
                    };
                    let encoded = encode_target(&target_doc)?;
                    self.targets.insert_one(encoded).session(&mut *tx).await?;
                }

                let updated_lane = decode_lane_release(
                    &self
                        .lane_releases
                        .find_one(doc! { "_id": input.lane.as_str() })
                        .session(&mut *tx)
                        .await?
                        .ok_or(WarmPoolV2StoreError::NotFound)?,
                )?;
                let candidate_target = decode_target(
                    &self
                        .targets
                        .find_one(doc! { "_id": &input.pool_id })
                        .session(&mut *tx)
                        .await?
                        .ok_or(WarmPoolV2StoreError::NotFound)?,
                )?;
                Ok(LaneStageOutcome {
                    lane: updated_lane,
                    candidate_target,
                    preempted_pool_id,
                })
            })
        })
        .await
    }

    pub(super) async fn tx_promote_lane_candidate_impl(
        &self,
        input: &PromoteLaneCandidateInput,
    ) -> Result<LanePromotionOutcome, WarmPoolV2StoreError> {
        if !valid_request(
            &input.candidate_pool_id,
            &input.owner_member,
            input.cooldown_ms,
        ) {
            return Err(WarmPoolV2StoreError::Invalid(
                "promote_lane_candidate_input",
            ));
        }

        // 3-RTT snapshot promotion: 1 batched $lookup read, 1 ordered bulk_write, 1 commit.
        // Only touches lane_releases and warm_pool_targets_v2 (never sandboxes/workspaces).
        let promoted = self
            .run_snapshot_tx_fast(true, |tx, _| {
                Box::pin(async move {
                    let started = Stamp::now();
                    let pipeline = vec![
                        doc! { "$match": { "_id": input.lane.as_str() } },
                        doc! { "$replaceWith": { "lane": "$$ROOT" } },
                        doc! { "$lookup": {
                            "from": self.targets.name(),
                            "pipeline": [
                                { "$match": { "_id": &input.candidate_pool_id } },
                                { "$limit": 1_i64 },
                            ],
                            "as": "candidate_target",
                        } },
                        doc! { "$lookup": {
                            "from": self.targets.name(),
                            "localField": "lane.active_default_pool_id",
                            "foreignField": "_id",
                            "as": "superseded_target",
                        } },
                    ];
                    let mut cursor = self
                        .lane_releases
                        .aggregate(pipeline)
                        .batch_size(2)
                        .session(&mut *tx)
                        .await?;
                    if !cursor.advance(&mut *tx).await? {
                        return Err(WarmPoolV2StoreError::NotFound);
                    }
                    let mut batch = cursor.deserialize_current()?;
                    let Some(Bson::Document(raw_lane)) = batch.remove("lane") else {
                        return Err(WarmPoolV2StoreError::Invalid("lane_release"));
                    };
                    let cand_raw = take_first_lookup_doc(&mut batch, "candidate_target")?;
                    let old_raw = take_first_lookup_doc(&mut batch, "superseded_target")?;

                    let current_lane = decode_lane_release(&raw_lane)?;
                    let release_seq_before = current_lane.release.release_seq;
                    let (mut promoted_release, superseded_pool_id) =
                        current_lane.release.promote_candidate(
                            &input.candidate_pool_id,
                            input.candidate_release_seq,
                            input.now_ms,
                        )?;
                    let active_image = promoted_release
                        .active_image
                        .as_deref()
                        .ok_or(WarmPoolV2StoreError::Invalid("promoted_active_image"))?;
                    let next_seq = signed_u64(promoted_release.release_seq, "release_seq")?;

                    let (final_lease, write_op_lease) = plan_promotion_lease(
                        current_lane.release.op_lease.as_ref(),
                        input.expected_lane_fence,
                        input.lane,
                        promoted_release.release_seq,
                        &input.owner_member,
                        input.now_ms,
                    )?;
                    let lane_filter = lifecycle_admission_filter(
                        input.lane.as_str(),
                        input.expected_lane_fence,
                        LANE_RELEASE_ACTIVE_STATUS,
                        Document::new(),
                    )?;
                    let mut lane_set = doc! {
                        "release_seq": next_seq,
                        "active_image": active_image,
                        "active_default_pool_id": &input.candidate_pool_id,
                        "candidate": Bson::Null,
                        "updated_at_ms": input.now_ms,
                    };
                    let current_last_fence = raw_lane
                        .get_i64("last_op_fence")
                        .ok()
                        .and_then(|v| u64::try_from(v).ok())
                        .unwrap_or(0);
                    if write_op_lease {
                        let next_last = current_last_fence.max(final_lease.op_fence);
                        lane_set.insert("op_lease", encode_op_lease(&final_lease)?);
                        lane_set.insert("last_op_fence", signed_u64(next_last, "last_op_fence")?);
                    }

                    // Validate candidate target before dispatching the single bulk_write.
                    let cand_raw = cand_raw.ok_or(WarmPoolV2StoreError::NotFound)?;
                    let cand_doc = decode_target(&cand_raw)?;
                    let activation = plan_activation(
                        input.lane,
                        &cand_doc.target,
                        &cand_doc.image,
                        active_image,
                    )
                    .map_err(|error| match error {
                        ActivationRefusal::WrongTarget => {
                            WarmPoolV2StoreError::Conflict("candidate_not_lane_default")
                        }
                        ActivationRefusal::Transition(error) => error.into(),
                    })?;

                    let mut drain = None;
                    if let Some(old_pool_id) = distinct_predecessor(
                        superseded_pool_id.as_deref(),
                        &input.candidate_pool_id,
                    ) {
                        if let Some(old_raw) = old_raw {
                            let old_doc = decode_target(&old_raw)?;
                            if let Some(status) =
                                observed_drain_status(old_pool_id, &old_doc.target)
                            {
                                validate_status_transition(
                                    status,
                                    WarmPoolStatus::Draining,
                                    old_doc.target.active_claims,
                                )?;
                                drain = Some(
                                    plan_drain(
                                        old_pool_id,
                                        status,
                                        input.now_ms,
                                        input.cooldown_ms,
                                    )
                                    .map_err(|_| {
                                        WarmPoolV2StoreError::Invalid("retire_eligible_after_ms")
                                    })?,
                                );
                            }
                        }
                    }

                    let mut models: Vec<WriteModel> = Vec::with_capacity(3);
                    for write in plan_writes(activation, drain).into_iter().flatten() {
                        let model = match write {
                            PromotionWrite::PublishLane => UpdateOneModel::builder()
                                .namespace(self.lane_releases.namespace())
                                .filter(lane_filter.clone())
                                .update(doc! { "$set": lane_set.clone() })
                                .build(),
                            PromotionWrite::Activate { from, to } => UpdateOneModel::builder()
                                .namespace(self.targets.namespace())
                                .filter(doc! {
                                    "_id": &input.candidate_pool_id,
                                    "status": from.as_str(),
                                    "mode": WarmPoolMode::LaneDefault.as_str(),
                                    "lane_machine": input.lane.is_machine(),
                                })
                                .update(doc! {
                                    "$set": {
                                        "status": to.as_str(),
                                        "updated_at_ms": input.now_ms,
                                    }
                                })
                                .build(),
                            PromotionWrite::Drain {
                                pool,
                                to,
                                target_replicas,
                                revision_delta,
                            } => UpdateOneModel::builder()
                                .namespace(self.targets.namespace())
                                .filter(doc! { "_id": pool.pool_id, "status": pool.guard.as_str() })
                                .update(doc! {
                                    "$set": {
                                        "status": to.as_str(),
                                        "target_replicas": target_replicas,
                                        "retire_eligible_after_ms": pool.eligible_after_ms,
                                        "updated_at_ms": input.now_ms,
                                    },
                                    "$inc": { "revision": revision_delta },
                                })
                                .build(),
                        };
                        models.push(model.into());
                    }

                    let authority = Some((final_lease.op_id.clone(), final_lease.op_fence));
                    promoted_release.op_lease = Some(final_lease);
                    promoted_release
                        .validate()
                        .map_err(|_| WarmPoolV2StoreError::Invalid("lane_release"))?;

                    let expected_matched = i64::try_from(models.len())
                        .map_err(|_| WarmPoolV2StoreError::Invalid("promote_bulk_len"))?;
                    let summary = self
                        .client
                        .bulk_write(models)
                        .ordered(true)
                        .session(&mut *tx)
                        .await?;
                    if summary.matched_count != expected_matched {
                        return Err(WarmPoolV2StoreError::Conflict("lane_promote_raced"));
                    }

                    let updated_lane = LaneReleaseDoc {
                        release: promoted_release,
                        candidate_target_replicas: None,
                        updated_at_ms: input.now_ms,
                    };
                    Ok(Some((
                        updated_lane,
                        superseded_pool_id,
                        release_seq_before,
                        authority,
                        started,
                    )))
                })
            })
            .await?
            .ok_or(WarmPoolV2StoreError::Conflict("lane_promote_raced"))?;
        let committed = Stamp::now();
        let (lane, superseded_pool_id, release_seq_before, authority, started) = promoted;
        Ok(LanePromotionOutcome {
            lane,
            promoted_pool_id: input.candidate_pool_id.clone(),
            superseded_pool_id,
            release_seq_before,
            op_id: authority.as_ref().map(|(op_id, _)| op_id.clone()),
            op_fence: authority.map(|(_, op_fence)| op_fence),
            txn: TxnWindow { started, committed },
        })
    }
}

fn take_first_lookup_doc(
    batch: &mut Document,
    field: &'static str,
) -> Result<Option<Document>, WarmPoolV2StoreError> {
    let Some(Bson::Array(items)) = batch.remove(field) else {
        return Err(WarmPoolV2StoreError::Invalid(field));
    };
    match items.into_iter().next() {
        None => Ok(None),
        Some(Bson::Document(doc)) => Ok(Some(doc)),
        Some(_) => Err(WarmPoolV2StoreError::Invalid(field)),
    }
}

fn plan_promotion_lease(
    current_lease: Option<&PoolOpLease>,
    expected_lane_fence: Option<u64>,
    lane: WarmPoolLane,
    next_release_seq: u64,
    owner_member: &str,
    now_ms: i64,
) -> Result<(PoolOpLease, bool), WarmPoolV2StoreError> {
    match select_promotion_lease(current_lease, expected_lane_fence, owner_member) {
        Err(PromotionLeaseRefusal::StaleFence) => Err(WarmPoolV2StoreError::StaleFence),
        Err(PromotionLeaseRefusal::Superseded) => Err(WarmPoolV2StoreError::Superseded),
        Ok(PromotionLeaseAction::Keep(lease)) => Ok((lease.clone(), false)),
        Ok(PromotionLeaseAction::TakeOver(lease)) => {
            let advanced = lease
                .advance_for_promotion(owner_member.to_owned(), now_ms)
                .ok_or(WarmPoolV2StoreError::Invalid("promote_op_lease"))?;
            Ok((advanced, true))
        }
        Ok(PromotionLeaseAction::Start) => {
            let fresh = PoolOpLease::successor(
                None,
                format!("promote:{}:{next_release_seq}", lane.as_str()),
                PoolOpKind::PromoteCandidate,
                owner_member.to_owned(),
                now_ms,
            )
            .ok_or(WarmPoolV2StoreError::Invalid("promote_op_lease"))?;
            Ok((fresh, true))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promotion_lease_keeps_fence_for_same_owner_and_advances_only_on_takeover() {
        let staged = PoolOpLease::successor(
            None,
            "stage:1".into(),
            PoolOpKind::PrepareCandidate,
            "member-a".into(),
            10_000,
        )
        .unwrap();
        let (same, write_same) = plan_promotion_lease(
            Some(&staged),
            Some(staged.op_fence),
            WarmPoolLane::Agent,
            2,
            "member-a",
            20_000,
        )
        .unwrap();
        assert!(!write_same);
        assert_eq!(same, staged);

        let (takeover, write_takeover) = plan_promotion_lease(
            Some(&staged),
            Some(staged.op_fence),
            WarmPoolLane::Agent,
            2,
            "member-b",
            20_000,
        )
        .unwrap();
        assert!(write_takeover);
        assert_eq!(takeover.op_id, staged.op_id);
        assert_eq!(takeover.op_fence, staged.op_fence + 1);
        assert_eq!(takeover.originating_fence(), staged.op_fence);
        assert_eq!(takeover.owner_member, "member-b");

        let (fresh, write_fresh) =
            plan_promotion_lease(None, None, WarmPoolLane::Agent, 2, "member-a", 20_000).unwrap();
        assert!(write_fresh);
        assert_eq!(fresh.op_fence, 1);

        assert!(matches!(
            plan_promotion_lease(
                Some(&staged),
                Some(99),
                WarmPoolLane::Agent,
                2,
                "member-a",
                20_000
            ),
            Err(WarmPoolV2StoreError::StaleFence)
        ));
        assert!(matches!(
            plan_promotion_lease(None, Some(1), WarmPoolLane::Agent, 2, "member-a", 20_000),
            Err(WarmPoolV2StoreError::Superseded)
        ));
    }
}
