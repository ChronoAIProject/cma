//! Resize the active default in the caller's snapshot transaction.

use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::{
    lane_release_bson::decode_pool_lane_release,
    lane_retarget_policy::{plan_lane_retarget_update, LaneRetargetObservation},
    pool_bson_fields::bson_field_has_type,
};
use crate::{
    claim_cleanup_policy::pool_write_matched,
    warm_pool::{WarmPoolLane, WarmPoolStatus},
};

/// Failure to read the selected lane or update its target.
#[derive(Debug, thiserror::Error)]
pub enum PoolLaneRetargetError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid pool lane field {0}")]
    Invalid(&'static str),
}

/// Resize the selected Active default after the caller admits the requested size.
// formal: blocked — Read the lane and write the planned target in the same transaction. | mongodb::ClientSession and BSON | plan_lane_retarget_update preserves the selected pool and stored operator size, and pool_write_matched checks the update receipt. | lane_retarget_writes_only_the_selected_active_default
pub async fn retarget_native_lane_default(
    lanes: &Collection<Document>,
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    lane: WarmPoolLane,
    pool_id: &str,
    replicas: u32,
    now_ms: i64,
) -> Result<bool, PoolLaneRetargetError> {
    let raw_lane = lanes
        .find_one(doc! {"_id": lane.as_str(), "active_default_pool_id": pool_id})
        .session(&mut *tx)
        .await?;
    let decoded = raw_lane
        .as_ref()
        .map(decode_pool_lane_release)
        .transpose()
        .map_err(|error| PoolLaneRetargetError::Invalid(error.0))?;
    let observation = match &decoded {
        Some(lane) => LaneRetargetObservation::Selected {
            active_pool_id: lane.release.active_default_pool_id.as_deref(),
            operator: lane.release.active_operator_replicas,
        },
        None => LaneRetargetObservation::Missing,
    };
    let Some(write) = plan_lane_retarget_update(pool_id, replicas, now_ms, observation) else {
        return Ok(false);
    };
    let updated = targets
        .update_one(
            doc! {
                "_id": write.pool_id,
                "status": WarmPoolStatus::Active.as_str(),
                "$expr": { "$and": [
                    bson_field_has_type("$_id", "string"),
                    bson_field_has_type("$status", "string"),
                ] },
            },
            doc! {
                "$set": {"target_replicas": i64::from(write.replicas), "updated_at_ms": write.now_ms},
                "$inc": {"revision": 1_i64},
            },
        )
        .session(tx)
        .await?;
    Ok(pool_write_matched(updated.matched_count))
}
