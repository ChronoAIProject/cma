//! Lane release bootstrap seeding, expired candidate abort, and shard-scoped read queries.

use cma_am_mongo_primitives::guarded::{transition_with_fence, TransitionOutcome};
use futures_util::TryStreamExt as _;
use layer2_core::warm_pool::{
    LaneRelease, WarmPoolLane, WarmPoolStatus, LANE_RELEASE_ACTIVE_STATUS,
};
use mongodb::bson::{doc, Bson};

use super::{
    documents::{decode_lane_release, decode_target, encode_lane_release},
    LaneReleaseDoc, MongoWarmPoolV2Store, WarmPoolV2StoreError,
};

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

    pub(super) async fn tx_abort_expired_candidate_impl(
        &self,
        lane: WarmPoolLane,
        expected_lane_fence: u64,
        candidate_pool_id: &str,
        now_ms: i64,
    ) -> Result<bool, WarmPoolV2StoreError> {
        if candidate_pool_id.is_empty() {
            return Err(WarmPoolV2StoreError::Invalid("candidate_pool_id"));
        }

        self.run_snapshot_tx(|tx| {
            Box::pin(async move {
                let raw_lane = self
                    .lane_releases
                    .find_one(doc! { "_id": lane.as_str() })
                    .session(&mut *tx)
                    .await?
                    .ok_or(WarmPoolV2StoreError::NotFound)?;
                let current_lane = decode_lane_release(&raw_lane)?;
                let Some(candidate) = current_lane.release.candidate.as_ref() else {
                    return Ok(false);
                };
                if candidate.pool_id != candidate_pool_id || !candidate.is_expired(now_ms) {
                    return Ok(false);
                }

                match transition_with_fence(
                    &self.lane_releases,
                    tx,
                    lane.as_str(),
                    expected_lane_fence,
                    LANE_RELEASE_ACTIVE_STATUS,
                    doc! {
                        "$set": {
                            "candidate": Bson::Null,
                            "updated_at_ms": now_ms,
                        }
                    },
                )
                .await?
                {
                    TransitionOutcome::Applied => {}
                    TransitionOutcome::StaleFence => return Err(WarmPoolV2StoreError::StaleFence),
                    TransitionOutcome::Superseded => return Err(WarmPoolV2StoreError::Superseded),
                }

                if let Some(cand_raw) = self
                    .targets
                    .find_one(doc! { "_id": candidate_pool_id })
                    .session(&mut *tx)
                    .await?
                {
                    let cand_doc = decode_target(&cand_raw)?;
                    if cand_doc.target.status == WarmPoolStatus::Preparing {
                        let _ = self
                            .targets
                            .update_one(
                                doc! {
                                    "_id": candidate_pool_id,
                                    "status": WarmPoolStatus::Preparing.as_str(),
                                },
                                doc! {
                                    "$set": {
                                        "status": WarmPoolStatus::Draining.as_str(),
                                        "target_replicas": 0_i64,
                                        "retire_eligible_after_ms": now_ms,
                                        "updated_at_ms": now_ms,
                                    }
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
}
