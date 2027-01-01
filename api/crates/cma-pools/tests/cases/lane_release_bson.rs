use cma_pools::{
    decode_pool_lane_release, encode_pool_lane_release, pool_lane_count, pool_lane_from_label,
    stored_pool_lane_is_active,
    warm_pool::{LaneCandidateRelease, LaneRelease, LaneReleaseStatus, WarmPoolLane},
    LaneReleaseDoc, PoolLaneReleaseError,
};
use mongodb::bson::{doc, Bson};

#[test]
fn lane_labels_require_the_exact_stored_spellings() {
    assert_eq!(pool_lane_from_label("agent"), Some(WarmPoolLane::Agent));
    assert_eq!(pool_lane_from_label("machine"), Some(WarmPoolLane::Machine));
    assert_eq!(pool_lane_from_label("Agent"), None);
    assert_eq!(pool_lane_from_label("machine "), None);
    assert!(stored_pool_lane_is_active("active"));
    assert!(!stored_pool_lane_is_active("retired"));
    assert!(!stored_pool_lane_is_active("Active"));
}

#[test]
fn lane_counts_must_fit_the_named_field() {
    assert_eq!(pool_lane_count(65_535, 65_535), Some(65_535));
    assert_eq!(pool_lane_count(65_536, 65_535), None);
    assert_eq!(pool_lane_count(-1, u32::MAX), None);
    assert_eq!(pool_lane_count(0, 0), Some(0));
    assert_eq!(pool_lane_count(4_294_967_295, u32::MAX), Some(u32::MAX));
    assert_eq!(pool_lane_count(4_294_967_296, u32::MAX), None);
}

#[test]
fn lane_release_bson_keeps_field_width_order_and_refusals() {
    let legacy = doc! {
        "_id": "machine",
        "status": "active",
        "shard_id": 900_i32,
        "release_seq": 1_i32,
        "active_image": "example.invalid/runtime:v1",
        "active_default_pool_id": "old-pool",
        "active_operator_replicas": 2_i32,
        "candidate": {
            "pool_id": "candidate",
            "target_image": "example.invalid/runtime:v2",
            "release_seq": 2_i32,
            "registered_at_ms": 100_i32,
            "deadline_at_ms": 200_i32,
            "target_replicas": 4_i32,
        },
    };
    let expected = LaneReleaseDoc {
        release: LaneRelease {
            lane: WarmPoolLane::Machine,
            status: LaneReleaseStatus::Active,
            shard_id: 900,
            release_seq: 1,
            active_image: Some("example.invalid/runtime:v1".into()),
            active_default_pool_id: Some("old-pool".into()),
            active_operator_replicas: Some(2),
            candidate: Some(LaneCandidateRelease {
                pool_id: "candidate".into(),
                target_image: "example.invalid/runtime:v2".into(),
                release_seq: 2,
                registered_at_ms: 100,
                deadline_at_ms: 200,
            }),
            op_lease: None,
        },
        candidate_target_replicas: Some(4),
        updated_at_ms: 0,
    };
    assert_eq!(decode_pool_lane_release(&legacy), Ok(expected.clone()));
    let encoded = doc! {
        "_id": "machine",
        "status": "active",
        "shard_id": 900_i64,
        "release_seq": 1_i64,
        "active_image": "example.invalid/runtime:v1",
        "active_default_pool_id": "old-pool",
        "active_operator_replicas": 2_i64,
        "candidate": {
            "pool_id": "candidate",
            "target_image": "example.invalid/runtime:v2",
            "release_seq": 2_i64,
            "registered_at_ms": 100_i64,
            "deadline_at_ms": 200_i64,
            "target_replicas": 4_i64,
        },
        "op_lease": Bson::Null,
        "updated_at_ms": 0_i64,
    };
    assert_eq!(
        encode_pool_lane_release(&expected)
            .unwrap()
            .to_vec()
            .unwrap(),
        encoded.to_vec().unwrap()
    );

    let mut invalid = legacy;
    invalid.insert("status", "retired");
    invalid.insert("candidate", true);
    assert_eq!(
        decode_pool_lane_release(&invalid),
        Err(PoolLaneReleaseError("lane_release.status"))
    );
    invalid.insert("status", "active");
    assert_eq!(
        decode_pool_lane_release(&invalid),
        Err(PoolLaneReleaseError("candidate"))
    );
}
