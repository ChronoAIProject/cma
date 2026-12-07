//! Transactional lane release candidate staging and atomic cutover promotion.

use cma_am_mongo_primitives::guarded::{
    preempt_with_fence, preempt_with_known_fence, PreemptionOutcome,
};
use layer2_core::{
    sandbox::lifecycle::OpExecPhase,
    warm_pool::{
        pool_shard_id, validate_status_transition, PoolOpKind, PoolOpLease, WarmPoolMode,
        WarmPoolStatus, WarmPoolTarget, MAX_TARGET_REPLICAS,
    },
};
use mongodb::bson::{doc, Bson};

use super::{
    documents::{
        decode_lane_release, decode_target, encode_candidate, encode_preempt_lease_template,
        encode_target, signed_u64,
    },
    lease_ops::install_monotonic_pool_lease,
    LanePromotionOutcome, LaneStageOutcome, MongoWarmPoolV2Store, PromoteLaneCandidateInput,
    StageLaneCandidateInput, WarmPoolTargetDoc, WarmPoolV2StoreError,
};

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
        if input.candidate_pool_id.is_empty()
            || input.owner_member.is_empty()
            || input.cooldown_ms < 0
        {
            return Err(WarmPoolV2StoreError::Invalid(
                "promote_lane_candidate_input",
            ));
        }

        let (promoted, txn) = self
            .run_snapshot_tx_window(|tx, _| {
                Box::pin(async move {
                    let raw_lane = self
                        .lane_releases
                        .find_one(doc! { "_id": input.lane.as_str() })
                        .session(&mut *tx)
                        .await?
                        .ok_or(WarmPoolV2StoreError::NotFound)?;
                    let current_lane = decode_lane_release(&raw_lane)?;
                    let release_seq_before = current_lane.release.release_seq;
                    let (promoted_release, superseded_pool_id) =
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

                    let current_lease = current_lane.release.op_lease.as_ref();
                    if let Some(expected) = input.expected_lane_fence {
                        match current_lease.map(|lease| lease.op_fence) {
                            Some(actual) if actual == expected => {}
                            Some(_) => return Err(WarmPoolV2StoreError::StaleFence),
                            None => return Err(WarmPoolV2StoreError::Superseded),
                        }
                    } else if current_lease.is_some() {
                        return Err(WarmPoolV2StoreError::StaleFence);
                    }
                    let promoted_lease = match current_lease {
                        Some(lease) => lease
                            .advance_for_promotion(input.owner_member.clone(), input.now_ms)
                            .ok_or(WarmPoolV2StoreError::Invalid("promote_op_lease"))?,
                        None => PoolOpLease::successor(
                            None,
                            format!(
                                "promote:{}:{}",
                                input.lane.as_str(),
                                promoted_release.release_seq
                            ),
                            PoolOpKind::PromoteCandidate,
                            input.owner_member.clone(),
                            input.now_ms,
                        )
                        .ok_or(WarmPoolV2StoreError::Invalid("promote_op_lease"))?,
                    };
                    let promoted_lease_template = encode_preempt_lease_template(
                        &promoted_lease.op_id,
                        promoted_lease.op_kind,
                        &promoted_lease.owner_member,
                        (promoted_lease.originating_fence() != promoted_lease.op_fence)
                            .then_some(promoted_lease.originating_fence()),
                        promoted_lease.lease_until_ms,
                        promoted_lease.deadline_at_ms,
                        promoted_lease.phase,
                    )?;
                    let lane_mutation = doc! {
                        "$set": {
                            "release_seq": next_seq,
                            "active_image": active_image,
                            "active_default_pool_id": &input.candidate_pool_id,
                            "candidate": Bson::Null,
                            "updated_at_ms": input.now_ms,
                        }
                    };
                    let promoted_fence = match preempt_with_known_fence(
                        &self.lane_releases,
                        tx,
                        input.lane.as_str(),
                        input.expected_lane_fence,
                        promoted_lease_template,
                        lane_mutation,
                    )
                    .await?
                    {
                        PreemptionOutcome::Applied { fence } => fence,
                        PreemptionOutcome::StaleFence => {
                            return Err(WarmPoolV2StoreError::StaleFence);
                        }
                        PreemptionOutcome::Superseded => {
                            return Err(WarmPoolV2StoreError::Superseded);
                        }
                    };
                    let authority = Some((promoted_lease.op_id, promoted_fence));

                    // Promote candidate target Preparing -> Active (or keep Active idempotently),
                    // strictly requiring a matching LaneDefault target on this lane and image.
                    let cand_raw = self
                        .targets
                        .find_one(doc! { "_id": &input.candidate_pool_id })
                        .session(&mut *tx)
                        .await?
                        .ok_or(WarmPoolV2StoreError::NotFound)?;
                    let cand_doc = decode_target(&cand_raw)?;
                    if cand_doc.target.mode != WarmPoolMode::LaneDefault
                        || cand_doc.target.lane_machine != input.lane.is_machine()
                        || cand_doc.image != active_image
                    {
                        return Err(WarmPoolV2StoreError::Conflict("candidate_not_lane_default"));
                    }
                    if cand_doc.target.status != WarmPoolStatus::Active {
                        validate_status_transition(
                            cand_doc.target.status,
                            WarmPoolStatus::Active,
                            cand_doc.target.active_claims,
                        )?;
                        let updated = self
                            .targets
                            .update_one(
                                doc! {
                                    "_id": &input.candidate_pool_id,
                                    "status": cand_doc.target.status.as_str(),
                                    "mode": WarmPoolMode::LaneDefault.as_str(),
                                    "lane_machine": input.lane.is_machine(),
                                },
                                doc! {
                                    "$set": {
                                        "status": WarmPoolStatus::Active.as_str(),
                                        "updated_at_ms": input.now_ms,
                                    }
                                },
                            )
                            .session(&mut *tx)
                            .await?;
                        if updated.matched_count != 1 {
                            return Err(WarmPoolV2StoreError::Conflict("candidate_promote_raced"));
                        }
                    }

                    // Move superseded active default pool into Draining with cooldown window.
                    if let Some(old_pool_id) = superseded_pool_id
                        .as_deref()
                        .filter(|old| *old != input.candidate_pool_id.as_str())
                    {
                        if let Some(old_raw) = self
                            .targets
                            .find_one(doc! { "_id": old_pool_id })
                            .session(&mut *tx)
                            .await?
                        {
                            let old_doc = decode_target(&old_raw)?;
                            if matches!(
                                old_doc.target.status,
                                WarmPoolStatus::Preparing | WarmPoolStatus::Active
                            ) {
                                validate_status_transition(
                                    old_doc.target.status,
                                    WarmPoolStatus::Draining,
                                    old_doc.target.active_claims,
                                )?;
                                let eligible_after =
                                    input.now_ms.checked_add(input.cooldown_ms).ok_or(
                                        WarmPoolV2StoreError::Invalid("retire_eligible_after_ms"),
                                    )?;
                                let updated = self
                                    .targets
                                    .update_one(
                                        doc! {
                                            "_id": old_pool_id,
                                            "status": old_doc.target.status.as_str(),
                                        },
                                        doc! {
                                            "$set": {
                                                "status": WarmPoolStatus::Draining.as_str(),
                                                "target_replicas": 0_i64,
                                                "retire_eligible_after_ms": eligible_after,
                                                "updated_at_ms": input.now_ms,
                                            },
                                            "$inc": { "revision": 1_i64 },
                                        },
                                    )
                                    .session(&mut *tx)
                                    .await?;
                                if updated.matched_count != 1 {
                                    return Err(WarmPoolV2StoreError::Conflict(
                                        "superseded_pool_drain_raced",
                                    ));
                                }
                            }
                        }
                    }

                    let updated_lane = decode_lane_release(
                        &self
                            .lane_releases
                            .find_one(doc! { "_id": input.lane.as_str() })
                            .session(&mut *tx)
                            .await?
                            .ok_or(WarmPoolV2StoreError::NotFound)?,
                    )?;
                    Ok((
                        updated_lane,
                        superseded_pool_id,
                        release_seq_before,
                        authority,
                    ))
                })
            })
            .await?;
        let (lane, superseded_pool_id, release_seq_before, authority) = promoted;
        Ok(LanePromotionOutcome {
            lane,
            promoted_pool_id: input.candidate_pool_id.clone(),
            superseded_pool_id,
            release_seq_before,
            op_id: authority.as_ref().map(|(op_id, _)| op_id.clone()),
            op_fence: authority.map(|(_, op_fence)| op_fence),
            txn,
        })
    }
}
