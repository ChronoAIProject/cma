//! Lane release bootstrap seeding, candidate abort, default retargeting, and shard-scoped queries.

use cma_am_mongo_primitives::guarded::{transition_with_fence, TransitionOutcome};
use futures_util::TryStreamExt as _;
use layer2_core::warm_pool::{
    LaneRelease, WarmPoolLane, WarmPoolMode, WarmPoolStatus, LANE_RELEASE_ACTIVE_STATUS,
    MAX_TARGET_REPLICAS,
};
use layer3_adapter::agent_sandbox::NativePoolConfiguration;
use mongodb::bson::{doc, Bson};

use super::{
    documents::{decode_lane_release, decode_target, encode_lane_release, signed_u64},
    LaneReleaseDoc, MongoWarmPoolV2Store, WarmPoolV2StoreError,
};

/// Durable WPv2 resolution for a direct Sandbox Create shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WritablePoolShape {
    /// A non-retired writable WPv2 target already exists for this exact logical shape.
    Live { pool_id: String, active: bool },
    /// A matching generation is currently Draining or Removing; caller must retry instead of
    /// falling back to a retired native pool definition.
    Transitioning,
    /// No live or transitioning WPv2 target exists; `next_generation > 0` indicates earlier
    /// generations retired and must never be recreated in Kubernetes.
    Absent { next_generation: u64 },
}

impl MongoWarmPoolV2Store {
    /// Idempotently seed both `agent` and `machine` `lane_releases` documents without DDL.
    pub(super) async fn bootstrap_seed_lane_releases_impl(
        &self,
        agent_image: Option<&str>,
        machine_image: Option<&str>,
        now_ms: i64,
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError> {
        let mut results = Vec::with_capacity(2);
        for (lane, image) in [
            (WarmPoolLane::Agent, agent_image),
            (WarmPoolLane::Machine, machine_image),
        ] {
            let mut release = LaneRelease::bootstrap(lane);
            if let Some(img) = image.filter(|s| !s.trim().is_empty()) {
                release.active_image = Some(img.to_owned());
            }
            let seed_doc = LaneReleaseDoc {
                release,
                candidate_target_replicas: None,
                updated_at_ms: now_ms,
            };
            let encoded = encode_lane_release(&seed_doc)?;
            self.lane_releases
                .update_one(
                    doc! { "_id": lane.as_str() },
                    doc! { "$setOnInsert": encoded },
                )
                .upsert(true)
                .await?;
            let persisted = self
                .lane_releases
                .find_one(doc! { "_id": lane.as_str() })
                .await?
                .ok_or(WarmPoolV2StoreError::NotFound)?;
            results.push(decode_lane_release(&persisted)?);
        }
        Ok(results)
    }

    #[cfg(test)]
    pub(super) async fn tx_abort_expired_candidate_impl(
        &self,
        lane: WarmPoolLane,
        expected_lane_fence: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        self.tx_abort_lane_candidate_inner(
            lane,
            None,
            Some(expected_lane_fence),
            candidate_pool_id,
            true,
            now_ms,
        )
        .await
    }

    /// Abort a staged candidate (for either 900s expiry or superseding release),
    /// with `expected_release_seq` guarding against a concurrent release.
    pub(super) async fn tx_abort_lane_candidate_impl(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        self.tx_abort_lane_candidate_inner(
            lane,
            Some(expected_release_seq),
            None,
            candidate_pool_id,
            false,
            now_ms,
        )
        .await
    }

    async fn tx_abort_lane_candidate_inner(
        &self,
        lane: WarmPoolLane,
        expected_release_seq: Option<u64>,
        expected_lane_fence: Option<u64>,
        candidate_pool_id: &str,
        require_expired: bool,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        if candidate_pool_id.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("candidate_pool_id"));
        }

        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                let raw_lane = self
                    .lane_releases
                    .find_one(doc! { "_id": lane.as_str() })
                    .session(&mut *tx)
                    .await?
                    .ok_or(WarmPoolV2StoreError::NotFound)?;
                let current_lane = decode_lane_release(&raw_lane)?;
                if expected_release_seq.is_some_and(|seq| current_lane.release.release_seq != seq) {
                    return Ok(false);
                }
                let Some(candidate) = current_lane.release.candidate.as_ref() else {
                    return Ok(false);
                };
                if candidate.pool_id != candidate_pool_id
                    || (require_expired && !candidate.is_expired(now_ms))
                {
                    return Ok(false);
                }

                let lane_mutation = doc! {
                    "$set": {
                        "candidate": Bson::Null,
                        "updated_at_ms": now_ms,
                    }
                };
                if let Some(fence) = expected_lane_fence {
                    match transition_with_fence(
                        &self.lane_releases,
                        tx,
                        lane.as_str(),
                        fence,
                        LANE_RELEASE_ACTIVE_STATUS,
                        lane_mutation,
                    )
                    .await?
                    {
                        TransitionOutcome::Applied => {}
                        TransitionOutcome::StaleFence => {
                            return Err(WarmPoolV2StoreError::StaleFence);
                        }
                        TransitionOutcome::Superseded => {
                            return Err(WarmPoolV2StoreError::Superseded);
                        }
                    }
                } else {
                    let seq_i64 = signed_u64(current_lane.release.release_seq, "release_seq")?;
                    let res = self
                        .lane_releases
                        .update_one(
                            doc! {
                                "_id": lane.as_str(),
                                "status": LANE_RELEASE_ACTIVE_STATUS,
                                "release_seq": seq_i64,
                                "candidate.pool_id": candidate_pool_id,
                            },
                            lane_mutation,
                        )
                        .session(&mut *tx)
                        .await?;
                    if res.matched_count != 1 {
                        return Ok(false);
                    }
                }

                if let Some(cand_raw) = self
                    .targets
                    .find_one(doc! { "_id": candidate_pool_id })
                    .session(&mut *tx)
                    .await?
                {
                    let cand_doc = decode_target(&cand_raw)?;
                    if matches!(
                        cand_doc.target.status,
                        WarmPoolStatus::Preparing | WarmPoolStatus::Active
                    ) {
                        let max_fence = cand_doc
                            .last_op_fence
                            .max(cand_doc.target.op_lease.as_ref().map_or(0, |l| l.op_fence));
                        let _ = self
                            .targets
                            .update_one(
                                doc! {
                                    "_id": candidate_pool_id,
                                    "status": cand_doc.target.status.as_str(),
                                },
                                doc! {
                                    "$set": {
                                        "status": WarmPoolStatus::Draining.as_str(),
                                        "target_replicas": 0_i64,
                                        "retire_eligible_after_ms": now_ms,
                                        "op_lease": Bson::Null,
                                        "last_op_fence": signed_u64(max_fence, "last_op_fence")?,
                                        "updated_at_ms": now_ms,
                                    },
                                    "$inc": { "revision": 1_i64 },
                                },
                            )
                            .session(&mut *tx)
                            .await?;
                    }
                }
                Ok(true)
            })
        })
        .await
    }

    /// Update an active lane default pool's `target_replicas` in place.
    pub(super) async fn tx_retarget_lane_default_impl(
        &self,
        lane: WarmPoolLane,
        pool_id: &str,
        target_replicas: u32,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        if pool_id.is_empty() || target_replicas > MAX_TARGET_REPLICAS {
            return Err(WarmPoolV2StoreError::Invalid("retarget_lane_default_input"));
        }
        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                let Some(raw_lane) = self
                    .lane_releases
                    .find_one(doc! {
                        "_id": lane.as_str(),
                        "active_default_pool_id": pool_id,
                    })
                    .session(&mut *tx)
                    .await?
                else {
                    return Ok(false);
                };
                let _ = decode_lane_release(&raw_lane)?;
                let updated = self
                    .targets
                    .update_one(
                        doc! {
                            "_id": pool_id,
                            "status": WarmPoolStatus::Active.as_str(),
                        },
                        doc! {
                            "$set": {
                                "target_replicas": i64::from(target_replicas),
                                "updated_at_ms": now_ms,
                            },
                            "$inc": { "revision": 1_i64 },
                        },
                    )
                    .session(&mut *tx)
                    .await?;
                Ok(updated.matched_count == 1)
            })
        })
        .await
    }

    pub(super) async fn list_owned_lane_releases_impl(
        &self,
        shards: &[u16],
    ) -> Result<Vec<LaneReleaseDoc>, WarmPoolV2StoreError> {
        if shards.is_empty() {
            return Ok(Vec::new());
        }
        let shard_list: Vec<i64> = shards.iter().copied().map(i64::from).collect();
        let mut cursor = self
            .lane_releases
            .find(doc! { "shard_id": { "$in": shard_list } })
            .sort(doc! { "shard_id": 1, "_id": 1 })
            .await?;
        let mut rows = Vec::new();
        while let Some(doc) = cursor.try_next().await? {
            rows.push(decode_lane_release(&doc)?);
        }
        Ok(rows)
    }

    pub(super) async fn get_lane_release_impl(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Option<LaneReleaseDoc>, WarmPoolV2StoreError> {
        let Some(raw) = self
            .lane_releases
            .find_one(doc! { "_id": lane.as_str() })
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(decode_lane_release(&raw)?))
    }

    /// Resolve the authoritative writable WPv2 target (or next non-retired generation) for a
    /// direct Create's exact shape so retired generations are never selected or recreated.
    pub(super) async fn resolve_writable_pool_for_shape_impl(
        &self,
        lane: WarmPoolLane,
        plan: &NativePoolConfiguration,
    ) -> Result<WritablePoolShape, WarmPoolV2StoreError> {
        let active_default_id = self
            .get_lane_release_impl(lane)
            .await?
            .and_then(|doc| doc.release.active_default_pool_id);
        let mut cursor = self
            .targets
            .find(doc! { "image": &plan.spec.image.uri })
            .await?;
        let mut best_active: Option<(u8, u64, String)> = None;
        let mut best_preparing: Option<(u8, u64, String)> = None;
        let mut has_transitioning = false;
        let mut max_occupied_or_retired_gen: Option<u64> = None;

        while let Some(raw) = cursor.try_next().await? {
            let doc = decode_target(&raw)?;
            let Some(cfg) = doc.configuration.as_ref() else {
                continue;
            };
            if !cfg.spec.same_logical_shape(&plan.spec) || cfg.pod_policy != plan.pod_policy {
                continue;
            }
            let generation = cfg.spec.generation;
            // Physical pool IDs omit the lane (pod_policy.rs:42), so count retired generations
            // and other-lane LaneDefault rows across BOTH lanes before filtering live candidates.
            if doc.target.status == WarmPoolStatus::Retired {
                max_occupied_or_retired_gen =
                    Some(max_occupied_or_retired_gen.map_or(generation, |m| m.max(generation)));
                continue;
            }
            if doc.target.mode == WarmPoolMode::LaneDefault
                && doc.target.lane_machine != lane.is_machine()
            {
                max_occupied_or_retired_gen =
                    Some(max_occupied_or_retired_gen.map_or(generation, |m| m.max(generation)));
                continue;
            }
            let rank = if active_default_id.as_deref() == Some(doc.target.pool_id.as_str()) {
                3_u8
            } else {
                match doc.target.mode {
                    WarmPoolMode::LaneDefault => 2,
                    WarmPoolMode::OperatorCustom => 1,
                    WarmPoolMode::OnDemandCold => 0,
                }
            };
            match doc.target.status {
                WarmPoolStatus::Active => {
                    let cand = (rank, generation, doc.target.pool_id);
                    if best_active
                        .as_ref()
                        .is_none_or(|b| (cand.0, cand.1) > (b.0, b.1))
                    {
                        best_active = Some(cand);
                    }
                }
                WarmPoolStatus::Preparing => {
                    let cand = (rank, generation, doc.target.pool_id);
                    if best_preparing
                        .as_ref()
                        .is_none_or(|b| (cand.0, cand.1) > (b.0, b.1))
                    {
                        best_preparing = Some(cand);
                    }
                }
                WarmPoolStatus::Draining | WarmPoolStatus::Removing => {
                    has_transitioning = true;
                }
                WarmPoolStatus::Retired => unreachable!("handled above"),
            }
        }
        if let Some((_, _, pool_id)) = best_active {
            return Ok(WritablePoolShape::Live {
                pool_id,
                active: true,
            });
        }
        if let Some((_, _, pool_id)) = best_preparing {
            return Ok(WritablePoolShape::Live {
                pool_id,
                active: false,
            });
        }
        if has_transitioning {
            return Ok(WritablePoolShape::Transitioning);
        }
        Ok(WritablePoolShape::Absent {
            next_generation: max_occupied_or_retired_gen.map_or(0, |g| g.saturating_add(1)),
        })
    }
}
