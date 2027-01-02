//! Idempotent persistence for the initial native lane pointers.

use mongodb::{
    bson::{doc, Document},
    Collection,
};

use super::{
    lane_bootstrap_policy::plan_lane_bootstrap,
    lane_release_bson::{decode_pool_lane_release, encode_pool_lane_release, LaneReleaseDoc},
};
use crate::warm_pool::LaneRelease;

/// A lane bootstrap write or its immediate readback failed.
#[derive(Debug, thiserror::Error)]
pub enum PoolLaneBootstrapError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid pool lane field {0}")]
    Invalid(&'static str),
    #[error("bootstrapped pool lane was not found")]
    Missing,
}

/// Seed missing native lane pointers and return both persisted records in bootstrap order.
// formal: blocked — Seed missing lanes and read back each stored lane before moving to the next. | mongodb::Collection and BSON | plan_lane_bootstrap fixes order and initial image; setOnInsert preserves the stored row. | lane_bootstrap_preserves_the_stored_pointer_and_the_read_order
pub async fn bootstrap_native_lane_releases(
    lanes: &Collection<Document>,
    agent_image: Option<&str>,
    machine_image: Option<&str>,
    now_ms: i64,
) -> Result<Vec<LaneReleaseDoc>, PoolLaneBootstrapError> {
    let mut results = Vec::with_capacity(2);
    for (lane, image) in plan_lane_bootstrap(agent_image, machine_image) {
        let mut release = LaneRelease::bootstrap(lane);
        release.active_image = image.map(str::to_owned);
        let seed = LaneReleaseDoc {
            release,
            candidate_target_replicas: None,
            updated_at_ms: now_ms,
        };
        let encoded = encode_pool_lane_release(&seed)
            .map_err(|error| PoolLaneBootstrapError::Invalid(error.0))?;
        lanes
            .update_one(doc! {"_id": lane.as_str()}, doc! {"$setOnInsert": encoded})
            .upsert(true)
            .await?;
        let raw = lanes
            .find_one(doc! {"_id": lane.as_str()})
            .await?
            .ok_or(PoolLaneBootstrapError::Missing)?;
        results.push(
            decode_pool_lane_release(&raw)
                .map_err(|error| PoolLaneBootstrapError::Invalid(error.0))?,
        );
    }
    Ok(results)
}
