//! Speculative 2-RTT fast path for same-owner lane candidate promotion.
//!
//! When the caller already read `lane_releases` before entering `timed_txn("promote")`
//! and still holds the lane's `op_lease`, promotion skips the in-transaction `$lookup`
//! aggregation and 14 KiB `configuration` BSON decode, issuing one guarded ordered
//! `bulk_write` + `commitTransaction`. Any precondition miss aborts cleanly with zero
//! committed state and falls back to the full 3-RTT `tx_promote_lane_candidate_impl`.

use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::warm_pool::{WarmPoolMode, WarmPoolStatus, LANE_RELEASE_ACTIVE_STATUS};
use mongodb::{
    bson::{doc, Bson},
    options::{UpdateOneModel, WriteModel},
};

use super::{
    documents::{signed_u64, LaneReleaseDoc},
    LanePromotionOutcome, MongoWarmPoolV2Store, PromoteLaneCandidateInput, WarmPoolV2StoreError,
};
use crate::telemetry::evidence::{Stamp, TxnWindow};

impl MongoWarmPoolV2Store {
    pub(super) async fn tx_promote_lane_candidate_with_hint_impl(
        &self,
        input: &PromoteLaneCandidateInput,
        hint: Option<&LaneReleaseDoc>,
    ) -> Result<LanePromotionOutcome, WarmPoolV2StoreError> {
        if let Some(lane_doc) = hint {
            if let Some(outcome) = self
                .try_fast_promote_lane_candidate(input, lane_doc)
                .await?
            {
                return Ok(outcome);
            }
        }
        self.tx_promote_lane_candidate_impl(input).await
    }

    async fn try_fast_promote_lane_candidate(
        &self,
        input: &PromoteLaneCandidateInput,
        current_lane: &LaneReleaseDoc,
    ) -> Result<Option<LanePromotionOutcome>, WarmPoolV2StoreError> {
        if input.candidate_pool_id.is_empty()
            || input.owner_member.is_empty()
            || input.cooldown_ms < 0
        {
            return Ok(None);
        }
        // Only take the speculative 2-RTT path for same-owner promotions where
        // `op_lease` stays untouched (`write_op_lease == false`, no `last_op_fence` write).
        let Some(lease) = current_lane.release.op_lease.as_ref() else {
            return Ok(None);
        };
        if lease.owner_member != input.owner_member
            || input.expected_lane_fence != Some(lease.op_fence)
        {
            return Ok(None);
        }
        let release_seq_before = current_lane.release.release_seq;
        let Ok((mut promoted_release, superseded_pool_id)) =
            current_lane.release.promote_candidate(
                &input.candidate_pool_id,
                input.candidate_release_seq,
                input.now_ms,
            )
        else {
            return Ok(None);
        };
        let Some(active_image) = promoted_release.active_image.clone() else {
            return Ok(None);
        };
        let prev_seq = signed_u64(release_seq_before, "release_seq")?;
        let next_seq = signed_u64(promoted_release.release_seq, "release_seq")?;
        let cand_seq = signed_u64(input.candidate_release_seq, "candidate.release_seq")?;
        let active_default_before = match current_lane.release.active_default_pool_id.as_deref() {
            Some(id) => Bson::String(id.to_owned()),
            None => Bson::Null,
        };
        let lane_filter = lifecycle_admission_filter(
            input.lane.as_str(),
            input.expected_lane_fence,
            LANE_RELEASE_ACTIVE_STATUS,
            doc! {
                "release_seq": prev_seq,
                "active_default_pool_id": active_default_before,
                "candidate.pool_id": &input.candidate_pool_id,
                "candidate.release_seq": cand_seq,
                "candidate.target_image": &active_image,
                "op_lease.owner_member": &input.owner_member,
            },
        )?;
        let lane_set = doc! {
            "release_seq": next_seq,
            "active_image": &active_image,
            "active_default_pool_id": &input.candidate_pool_id,
            "candidate": Bson::Null,
            "updated_at_ms": input.now_ms,
        };
        let superseded_drain = superseded_pool_id
            .as_deref()
            .filter(|old| *old != input.candidate_pool_id.as_str())
            .map(|old| {
                let eligible_after = input
                    .now_ms
                    .checked_add(input.cooldown_ms)
                    .ok_or(WarmPoolV2StoreError::Invalid("retire_eligible_after_ms"))?;
                Ok::<(&str, i64), WarmPoolV2StoreError>((old, eligible_after))
            })
            .transpose()?;

        promoted_release.op_lease = Some(lease.clone());
        if promoted_release.validate().is_err() {
            return Ok(None);
        }

        let lane_ns = self.lane_releases.namespace();
        let targets_ns = self.targets.namespace();
        let lane_machine = input.lane.is_machine();
        let now_ms = input.now_ms;
        let build_models = || -> Result<(Vec<WriteModel>, i64), WarmPoolV2StoreError> {
            let mut models: Vec<WriteModel> = Vec::with_capacity(3);
            models.push(
                UpdateOneModel::builder()
                    .namespace(lane_ns.clone())
                    .filter(lane_filter.clone())
                    .update(doc! { "$set": lane_set.clone() })
                    .build()
                    .into(),
            );
            models.push(
                UpdateOneModel::builder()
                    .namespace(targets_ns.clone())
                    .filter(doc! {
                        "_id": &input.candidate_pool_id,
                        "status": WarmPoolStatus::Preparing.as_str(),
                        "prepared_slots": {"$type":"long"},
                        "mode": WarmPoolMode::LaneDefault.as_str(),
                        "lane_machine": lane_machine,
                        "image": &active_image,
                    })
                    .update(doc! {
                        "$set": {
                            "status": WarmPoolStatus::Active.as_str(),
                            "updated_at_ms": now_ms,
                        }
                    })
                    .build()
                    .into(),
            );
            if let Some((old_pool_id, eligible_after)) = superseded_drain {
                models.push(
                    UpdateOneModel::builder()
                        .namespace(targets_ns.clone())
                        .filter(doc! {
                            "_id": old_pool_id,
                            "status": {
                                "$in": [
                                    WarmPoolStatus::Preparing.as_str(),
                                    WarmPoolStatus::Active.as_str(),
                                ]
                            },
                        })
                        .update(doc! {
                            "$set": {
                                "status": WarmPoolStatus::Draining.as_str(),
                                "target_replicas": 0_i64,
                                "retire_eligible_after_ms": eligible_after,
                                "updated_at_ms": now_ms,
                            },
                            "$inc": { "revision": 1_i64 },
                        })
                        .build()
                        .into(),
                );
            }
            let expected = i64::try_from(models.len())
                .map_err(|_| WarmPoolV2StoreError::Invalid("promote_bulk_len"))?;
            Ok((models, expected))
        };

        let started_opt = self
            .run_snapshot_tx_fast(true, |tx, _| {
                let built = build_models();
                Box::pin(async move {
                    let (models, expected_matched) = built?;
                    let started = Stamp::now();
                    let summary = self
                        .client
                        .bulk_write(models)
                        .ordered(true)
                        .session(&mut *tx)
                        .await?;
                    if summary.matched_count != expected_matched {
                        return Ok(None);
                    }
                    Ok(Some(started))
                })
            })
            .await?;

        let Some(started) = started_opt else {
            return Ok(None);
        };
        let committed = Stamp::now();
        Ok(Some(LanePromotionOutcome {
            lane: LaneReleaseDoc {
                release: promoted_release,
                candidate_target_replicas: None,
                updated_at_ms: now_ms,
            },
            promoted_pool_id: input.candidate_pool_id.clone(),
            superseded_pool_id,
            release_seq_before,
            op_id: Some(lease.op_id.clone()),
            op_fence: Some(lease.op_fence),
            txn: TxnWindow { started, committed },
        }))
    }
}
