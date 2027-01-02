use cma_pools::plan_lane_bootstrap;
use cma_pools::{
    decode_pool_lane_release, encode_pool_lane_candidate, encode_pool_lane_release,
    pool_lane_count, pool_lane_from_label, pool_signed_bson_field, pool_unsigned_bson_field,
    stored_pool_lane_is_active,
    warm_pool::{LaneCandidateRelease, LaneRelease, LaneReleaseStatus, WarmPoolLane},
    LaneReleaseDoc, PoolLaneReleaseError,
};
use mongodb::bson::{doc, Bson};

#[test]
fn pool_bson_fields_preserve_values_and_refusal_identity() {
    assert_eq!(pool_signed_bson_field(0, "active_claims"), Ok(0));
    assert_eq!(
        pool_signed_bson_field(i64::MAX as u64, "last_op_fence"),
        Ok(i64::MAX)
    );
    assert_eq!(
        pool_signed_bson_field(i64::MAX as u64 + 1, "last_op_fence"),
        Err(PoolLaneReleaseError("last_op_fence"))
    );
    assert_eq!(pool_unsigned_bson_field(0, "revision"), Ok(0));
    assert_eq!(
        pool_unsigned_bson_field(i64::MAX, "active_claims"),
        Ok(i64::MAX as u64)
    );
    assert_eq!(
        pool_unsigned_bson_field(-1, "revision"),
        Err(PoolLaneReleaseError("revision"))
    );
}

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
fn lane_candidate_bson_omits_absent_capacity_and_names_the_first_refusal() {
    let mut candidate = LaneCandidateRelease {
        pool_id: "candidate".into(),
        target_image: "example.invalid/runtime:v2".into(),
        release_seq: i64::MAX as u64,
        registered_at_ms: 100,
        deadline_at_ms: 200,
    };
    let expected = doc! {
        "pool_id": "candidate", "target_image": "example.invalid/runtime:v2",
        "release_seq": i64::MAX, "registered_at_ms": 100_i64, "deadline_at_ms": 200_i64,
    };
    assert_eq!(
        encode_pool_lane_candidate(&candidate, None)
            .unwrap()
            .to_vec()
            .unwrap(),
        expected.to_vec().unwrap()
    );
    candidate.release_seq += 1;
    assert_eq!(
        encode_pool_lane_candidate(&candidate, Some(4)),
        Err(PoolLaneReleaseError("candidate"))
    );
    candidate.release_seq = 5;
    candidate.pool_id.clear();
    assert_eq!(
        encode_pool_lane_candidate(&candidate, Some(4)),
        Err(PoolLaneReleaseError("candidate"))
    );
}

#[test]
fn lane_bson_distinguishes_missing_optional_values_from_malformed_fields() {
    let mut raw = doc! {
        "_id": "agent", "status": "active", "shard_id": 157_i32, "release_seq": 1_i32,
        "active_image": Bson::Null, "updated_at_ms": Bson::Null,
    };
    let row = decode_pool_lane_release(&raw).unwrap();
    assert_eq!(row.release.shard_id, 157);
    assert_eq!(row.release.release_seq, 1);
    assert_eq!(row.release.active_image, None);
    assert_eq!(row.release.active_default_pool_id, None);
    assert_eq!(row.updated_at_ms, 0);
    raw.insert("updated_at_ms", -1_i32);
    assert_eq!(decode_pool_lane_release(&raw).unwrap().updated_at_ms, -1);
    raw.insert("updated_at_ms", i64::MAX);
    assert_eq!(
        decode_pool_lane_release(&raw).unwrap().updated_at_ms,
        i64::MAX
    );

    for (name, malformed) in [
        ("shard_id", Bson::Int64(65_536)),
        ("release_seq", Bson::Int64(-1)),
        ("release_seq", Bson::Double(1.0)),
        ("active_image", Bson::Boolean(true)),
        ("active_default_pool_id", Bson::Int32(1)),
        ("active_operator_replicas", Bson::Int64(4_294_967_296)),
        ("updated_at_ms", Bson::Double(2.0)),
    ] {
        let mut invalid = raw.clone();
        invalid.insert(name, malformed);
        assert_eq!(
            decode_pool_lane_release(&invalid),
            Err(PoolLaneReleaseError(name))
        );
    }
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

#[test]
fn native_lane_bootstrap_keeps_the_original_pins_and_order() {
    assert_eq!(
        plan_lane_bootstrap(Some("runtime-agent"), Some("runtime-machine")),
        [
            (WarmPoolLane::Agent, Some("runtime-agent")),
            (WarmPoolLane::Machine, Some("runtime-machine")),
        ],
    );
    assert_eq!(
        plan_lane_bootstrap(Some(" \t"), Some("runtime-machine")),
        [
            (WarmPoolLane::Agent, None),
            (WarmPoolLane::Machine, Some("runtime-machine")),
        ],
    );
    assert_eq!(
        plan_lane_bootstrap(None, None),
        [(WarmPoolLane::Agent, None), (WarmPoolLane::Machine, None)],
    );
}

#[test]
fn lane_retarget_keeps_the_exact_pool_size_and_time() {
    use cma_pools::{plan_lane_retarget_update, LaneRetargetObservation, LaneRetargetUpdate};

    assert_eq!(
        plan_lane_retarget_update("pool-a", 7, -4, LaneRetargetObservation::Selected { active_pool_id: Some("pool-a"), operator: None }),
        Some(LaneRetargetUpdate {
            pool_id: "pool-a",
            replicas: 7,
            now_ms: -4,
        }),
    );
    assert_eq!(
        plan_lane_retarget_update("pool-b", 0, 8, LaneRetargetObservation::Selected { active_pool_id: Some("pool-b"), operator: Some(0) }),
        Some(LaneRetargetUpdate {
            pool_id: "pool-b",
            replicas: 0,
            now_ms: 8,
        }),
    );
    assert_eq!(
        plan_lane_retarget_update("pool-a", 4, 1, LaneRetargetObservation::Selected { active_pool_id: Some("pool-a"), operator: Some(3) }),
        None,
    );
    assert_eq!(
        plan_lane_retarget_update("pool-a", 3, 1, LaneRetargetObservation::Missing),
        None,
    );
    for active_pool_id in [None, Some("different")] {
        assert_eq!(
            plan_lane_retarget_update(
                "pool-a",
                7,
                -4,
                LaneRetargetObservation::Selected { active_pool_id, operator: None },
            ),
            None
        );
    }
}
