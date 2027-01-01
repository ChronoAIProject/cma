//! The lane pointer read and write used by operator selection.

use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use super::{
    lane_release_bson::decode_pool_lane_release, pool_bson_fields_policy::pool_signed_bson_field,
};
use crate::{
    claim_cleanup_policy::pool_write_matched,
    selection::{plan_operator_selection, OperatorSelection},
    warm_pool::{LaneRelease, WarmPoolLane},
};

/// Failure to read or replace the operator's observed lane pointer.
#[derive(Debug, thiserror::Error)]
pub enum PoolOperatorLaneError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid pool lane field {0}")]
    Invalid(&'static str),
    #[error("pool lane selection was superseded")]
    Superseded,
}

/// Read and decode the lane in the operator transaction.
// formal: blocked — Read the requested lane and decode its stored pointer in the caller session. | mongodb::ClientSession and BSON | WarmPoolLane::as_str and decode_pool_lane_release retain the key and the first invalid field. | operator_lane_publication_is_fenced_and_rolls_back_with_the_session
pub async fn read_operator_lane(
    lanes: &Collection<Document>,
    tx: &mut ClientSession,
    lane: WarmPoolLane,
) -> Result<Option<LaneRelease>, PoolOperatorLaneError> {
    let raw = lanes
        .find_one(doc! {"_id": lane.as_str()})
        .session(tx)
        .await?;
    raw.map(|raw| {
        decode_pool_lane_release(&raw)
            .map(|decoded| decoded.release)
            .map_err(|error| PoolOperatorLaneError::Invalid(error.0))
    })
    .transpose()
}

/// Publish the replacement pointer and return the same plan for the caller's candidate drain.
// formal: blocked — Publish the operator selection only at the observed lane sequence. | mongodb::ClientSession and BSON | plan_operator_selection names the replacement and its distinct candidate. pool_signed_bson_field preserves revisions and pool_write_matched accepts the CAS receipt. | operator_lane_publication_is_fenced_and_rolls_back_with_the_session
pub async fn publish_operator_lane<'a>(
    lanes: &Collection<Document>,
    tx: &mut ClientSession,
    lane: &'a LaneRelease,
    pool_id: &'a str,
    image: &'a str,
    replicas: u32,
    now_ms: i64,
) -> Result<OperatorSelection<'a>, PoolOperatorLaneError> {
    let selection = plan_operator_selection(lane, pool_id, image, replicas)
        .map_err(|_| PoolOperatorLaneError::Invalid("release_seq"))?;
    let observed = pool_signed_bson_field(lane.release_seq, "release_seq")
        .map_err(|error| PoolOperatorLaneError::Invalid(error.0))?;
    let successor = pool_signed_bson_field(selection.release_seq, "release_seq")
        .map_err(|error| PoolOperatorLaneError::Invalid(error.0))?;
    let result = lanes
        .update_one(
            doc! {"_id": lane.lane.as_str(), "release_seq": observed},
            doc! {"$set": {
                "active_default_pool_id": selection.pool_id,
                "active_image": selection.image,
                "active_operator_replicas": i64::from(selection.replicas),
                "release_seq": successor,
                "candidate": Bson::Null,
                "updated_at_ms": now_ms,
            }},
        )
        .session(tx)
        .await?;
    if !pool_write_matched(result.matched_count) {
        return Err(PoolOperatorLaneError::Superseded);
    }
    Ok(selection)
}
