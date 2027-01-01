//! BSON lane release and candidate records.

use mongodb::bson::{doc, Bson, Document};
use serde::{Deserialize, Serialize};

use super::{
    lane_release_bson_policy::{pool_lane_from_label, stored_pool_lane_is_active},
    op_lease_bson::{decode_pool_op_lease, encode_pool_op_lease},
    pool_bson_fields::{
        read_i64, read_opt_i64, read_opt_str, read_opt_u32, read_str, read_u16, read_u64,
        signed_u64,
    },
};
use crate::warm_pool::{
    LaneCandidateRelease, LaneRelease, LaneReleaseStatus, LANE_RELEASE_ACTIVE_STATUS,
};

pub use super::pool_bson_fields::PoolBsonFieldError as PoolLaneReleaseError;

/// Durable representation of a `lane_releases` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneReleaseDoc {
    pub release: LaneRelease,
    pub candidate_target_replicas: Option<u32>,
    pub updated_at_ms: i64,
}

// formal: blocked — Validate and encode the existing candidate and optional replica count. | mongodb::bson::Document | LaneCandidateRelease::validate admits the candidate and signed_value preserves the release sequence. | cma store::warm_pools_v2::documents::lane_release_codec_tests::lane_release_codec_keeps_candidate_order_and_legacy_defaults
pub fn encode_pool_lane_candidate(
    candidate: &LaneCandidateRelease,
    target_replicas: Option<u32>,
) -> Result<Document, PoolLaneReleaseError> {
    candidate
        .validate()
        .map_err(|_| PoolLaneReleaseError("candidate"))?;
    let mut doc = doc! {
        "pool_id": &candidate.pool_id,
        "target_image": &candidate.target_image,
        "release_seq": signed_u64(candidate.release_seq, "candidate.release_seq")?,
        "registered_at_ms": candidate.registered_at_ms,
        "deadline_at_ms": candidate.deadline_at_ms,
    };
    if let Some(replicas) = target_replicas {
        doc.insert("target_replicas", i64::from(replicas));
    }
    Ok(doc)
}

// formal: blocked — Validate and encode the whole lane release. | mongodb::bson::Document | LaneRelease::validate admits the model and the lane and operation lease codecs preserve the original fields. | cma store::warm_pools_v2::documents::lane_release_codec_tests::lane_release_codec_keeps_candidate_order_and_legacy_defaults
pub fn encode_pool_lane_release(doc: &LaneReleaseDoc) -> Result<Document, PoolLaneReleaseError> {
    doc.release
        .validate()
        .map_err(|_| PoolLaneReleaseError("lane_release"))?;
    let candidate = match &doc.release.candidate {
        Some(c) => Bson::Document(encode_pool_lane_candidate(
            c,
            doc.candidate_target_replicas,
        )?),
        None => Bson::Null,
    };
    let op_lease = match &doc.release.op_lease {
        Some(lease) => Bson::Document(
            encode_pool_op_lease(lease).map_err(|error| PoolLaneReleaseError(error.0))?,
        ),
        None => Bson::Null,
    };
    Ok(doc! {
        "_id": doc.release.lane.as_str(),
        "status": LANE_RELEASE_ACTIVE_STATUS,
        "shard_id": i64::from(doc.release.shard_id),
        "release_seq": signed_u64(doc.release.release_seq, "release_seq")?,
        "active_image": doc.release.active_image.as_deref().map(Bson::from).unwrap_or(Bson::Null),
        "active_default_pool_id": doc.release.active_default_pool_id.as_deref().map(Bson::from).unwrap_or(Bson::Null),
        "active_operator_replicas": doc.release.active_operator_replicas.map(|v| Bson::Int64(i64::from(v))).unwrap_or(Bson::Null),
        "candidate": candidate,
        "op_lease": op_lease,
        "updated_at_ms": doc.updated_at_ms,
    })
}

// formal: blocked — Decode the stored lane and preserve the first refused field. | mongodb::bson::Document and serde | pool_lane_from_label, stored_pool_lane_is_active, pool_lane_count and the existing candidate and lane validation admit the observed fields in the original order. | cma store::warm_pools_v2::documents::lane_release_codec_tests::lane_release_codec_preserves_the_first_refused_field
pub fn decode_pool_lane_release(raw: &Document) -> Result<LaneReleaseDoc, PoolLaneReleaseError> {
    let lane = pool_lane_from_label(read_str(raw, "_id")?).ok_or(PoolLaneReleaseError("lane"))?;
    if !stored_pool_lane_is_active(read_str(raw, "status")?) {
        return Err(PoolLaneReleaseError("lane_release.status"));
    }
    let (candidate, candidate_target_replicas) = match raw.get("candidate") {
        None | Some(Bson::Null) => (None, None),
        Some(Bson::Document(c)) => {
            let parsed = LaneCandidateRelease {
                pool_id: read_str(c, "pool_id")?.to_owned(),
                target_image: read_str(c, "target_image")?.to_owned(),
                release_seq: read_u64(c, "release_seq")?,
                registered_at_ms: read_i64(c, "registered_at_ms")?,
                deadline_at_ms: read_i64(c, "deadline_at_ms")?,
            };
            parsed
                .validate()
                .map_err(|_| PoolLaneReleaseError("candidate"))?;
            (Some(parsed), read_opt_u32(c, "target_replicas")?)
        }
        _ => return Err(PoolLaneReleaseError("candidate")),
    };
    let release = LaneRelease {
        lane,
        status: LaneReleaseStatus::Active,
        shard_id: read_u16(raw, "shard_id")?,
        release_seq: read_u64(raw, "release_seq")?,
        active_image: read_opt_str(raw, "active_image")?,
        active_default_pool_id: read_opt_str(raw, "active_default_pool_id")?,
        active_operator_replicas: read_opt_u32(raw, "active_operator_replicas")?,
        candidate,
        op_lease: decode_pool_op_lease(raw).map_err(|error| PoolLaneReleaseError(error.0))?,
    };
    release
        .validate()
        .map_err(|_| PoolLaneReleaseError("lane_release"))?;
    Ok(LaneReleaseDoc {
        release,
        candidate_target_replicas,
        updated_at_ms: read_opt_i64(raw, "updated_at_ms")?.unwrap_or(0),
    })
}
