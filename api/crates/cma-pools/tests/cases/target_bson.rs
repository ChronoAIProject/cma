use cma_pools::{
    decode_optional_pool_bson_document, decode_pool_target, encode_pool_bson_document,
    encode_pool_target, pool_target_durable_fence, pool_target_mode_from_label,
    pool_target_read_revision, pool_target_status_from_label, pool_target_write_revision,
    warm_pool::{
        next_signed_u64, pool_shard_id, PoolOpKind, PoolOpLease, WarmPoolMode, WarmPoolStatus,
        WarmPoolTarget,
    },
    AdminOpSettlementKey, PendingAdminSettlement, PoolTargetCodecError, WarmPoolTargetDoc,
};
use mongodb::bson::{doc, Bson, Document};
use serde::{Deserialize, Serialize};

#[test]
fn optional_provider_bson_keeps_the_requested_field_and_typed_payload() {
    #[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
    struct Binding {
        pool: String,
        generation: i64,
    }
    let binding = Binding {
        pool: "provider".into(),
        generation: 4,
    };
    let expected = doc! {"pool": "provider", "generation": 4_i64};
    assert_eq!(
        encode_pool_bson_document(&binding, "binding")
            .unwrap()
            .to_vec()
            .unwrap(),
        expected.to_vec().unwrap(),
    );
    assert_eq!(
        encode_pool_bson_document(&true, "binding"),
        Err(PoolTargetCodecError("binding"))
    );
    let raw = doc! {"binding": expected, "null": Bson::Null, "flag": true, "wrong": {"generation": "four"}};
    assert_eq!(
        decode_optional_pool_bson_document::<Binding>(&raw, "binding"),
        Ok(Some(binding))
    );
    assert_eq!(
        decode_optional_pool_bson_document::<Binding>(&raw, "missing"),
        Ok(None)
    );
    assert_eq!(
        decode_optional_pool_bson_document::<Binding>(&raw, "null"),
        Ok(None)
    );
    assert_eq!(
        decode_optional_pool_bson_document::<Binding>(&raw, "flag"),
        Err(PoolTargetCodecError("flag"))
    );
    assert_eq!(
        decode_optional_pool_bson_document::<Binding>(&raw, "wrong"),
        Err(PoolTargetCodecError("wrong"))
    );
}

#[test]
fn target_labels_keep_the_existing_spellings() {
    for (label, mode) in [
        ("lane_default", WarmPoolMode::LaneDefault),
        ("operator_custom", WarmPoolMode::OperatorCustom),
        ("on_demand_cold", WarmPoolMode::OnDemandCold),
    ] {
        assert_eq!(pool_target_mode_from_label(label), Some(mode));
    }
    assert_eq!(pool_target_mode_from_label("cold"), None);
    for (label, status) in [
        ("preparing", WarmPoolStatus::Preparing),
        ("active", WarmPoolStatus::Active),
        ("draining", WarmPoolStatus::Draining),
        ("removing", WarmPoolStatus::Removing),
        ("retired", WarmPoolStatus::Retired),
    ] {
        assert_eq!(pool_target_status_from_label(label), Some(status));
    }
    assert_eq!(pool_target_status_from_label("ready"), None);
}

#[test]
fn target_revisions_preserve_historical_zero_and_signed_bounds() {
    assert_eq!(pool_target_read_revision(None), 1);
    assert_eq!(pool_target_read_revision(Some(0)), 0);
    assert_eq!(pool_target_read_revision(Some(8)), 8);
    assert_eq!(pool_target_write_revision(0), Some(1));
    assert_eq!(pool_target_write_revision(8), Some(8));
    assert_eq!(pool_target_write_revision(i64::MAX as u64), Some(i64::MAX));
    assert_eq!(pool_target_write_revision(i64::MAX as u64 + 1), None);
    assert_eq!(next_signed_u64(0), Some(1));
    assert_eq!(next_signed_u64(i64::MAX as u64 - 1), Some(i64::MAX as u64));
    assert_eq!(next_signed_u64(i64::MAX as u64), None);
    assert_eq!(next_signed_u64(u64::MAX), None);
}

#[test]
fn target_fence_preserves_the_highest_authority() {
    assert_eq!(pool_target_durable_fence(None, None), 0);
    assert_eq!(pool_target_durable_fence(Some(9), Some(7)), 9);
    assert_eq!(pool_target_durable_fence(Some(7), Some(9)), 9);
    assert_eq!(pool_target_durable_fence(None, Some(8)), 8);
    assert_eq!(pool_target_durable_fence(Some(u64::MAX), Some(1)), u64::MAX);
}

#[test]
fn target_bson_keeps_the_typed_receipts_and_legacy_defaults() {
    let id = "pool-target-bson";
    let lease = PoolOpLease::successor(
        None,
        "fixture".into(),
        PoolOpKind::ResizePool,
        "member-a".into(),
        50,
    )
    .unwrap()
    .take_over("member-b".into(), 60)
    .unwrap();
    let row = WarmPoolTargetDoc {
        target: WarmPoolTarget {
            pool_id: id.into(),
            shard_id: pool_shard_id(id),
            lane_machine: true,
            mode: WarmPoolMode::OperatorCustom,
            status: WarmPoolStatus::Active,
            isolation_profile_sha256: "a".repeat(64),
            target_replicas: 2,
            operator_replicas: Some(2),
            active_claims: 1,
            release_seq: 5,
            retire_eligible_after_ms: None,
            last_detached_at_ms: 42,
            idle_ttl_ms: None,
            op_lease: Some(lease),
        },
        image: "example.invalid/runtime:v1".into(),
        configuration: Some(doc! {"profile": "fixture"}),
        binding: Some(doc! {"id": "provider-binding"}),
        revision: 1,
        last_op_fence: 2,
        reconcile_requested: true,
        pending_admin_settlement: Some(PendingAdminSettlement {
            op_id: "fixture".into(),
            key: AdminOpSettlementKey {
                subject: "operator".into(),
                route: "resize".into(),
                idempotency_key: "request-key".into(),
                status_code: 202,
            },
        }),
        observed_ready_replicas: 2,
        observed_spec_replicas: 2,
        last_reconciled_at_ms: Some(80),
        last_error: None,
        created_at_ms: 20,
        updated_at_ms: 80,
    };
    let mut encoded = encode_pool_target(&row).unwrap();
    assert_eq!(encoded.get_i64("revision").unwrap(), 1);
    assert_eq!(encoded.get_i64("last_op_fence").unwrap(), 2);
    assert_eq!(encoded.get_i64("active_claims").unwrap(), 1);
    assert_eq!(encoded.get_i64("release_seq").unwrap(), 5);
    assert_eq!(
        decode_pool_target::<Document, Document>(&encoded).unwrap(),
        row
    );
    encoded.remove("revision");
    encoded.remove("last_op_fence");
    encoded.remove("created_at_ms");
    encoded.remove("observed_ready_replicas");
    encoded.insert("reconcile_requested", "historical malformed flag");
    let restored = decode_pool_target::<Document, Document>(&encoded).unwrap();
    assert_eq!(restored.revision, 1);
    assert_eq!(restored.last_op_fence, 2);
    assert_eq!(restored.created_at_ms, 0);
    assert_eq!(restored.observed_ready_replicas, 0);
    assert!(!restored.reconcile_requested);

    encoded.insert("revision", -1_i32);
    assert_eq!(
        decode_pool_target::<Document, Document>(&encoded),
        Err(PoolTargetCodecError("revision"))
    );
    encoded.remove("revision");
    encoded.insert("last_op_fence", "2");
    assert_eq!(
        decode_pool_target::<Document, Document>(&encoded),
        Err(PoolTargetCodecError("last_op_fence"))
    );
    encoded.remove("last_op_fence");

    encoded.insert("configuration", true);
    encoded.insert("observed_ready_replicas", -1_i64);
    assert_eq!(
        decode_pool_target::<Document, Document>(&encoded),
        Err(PoolTargetCodecError("configuration")),
    );
    encoded.remove("configuration");
    assert_eq!(
        decode_pool_target::<Document, Document>(&encoded),
        Err(PoolTargetCodecError("observed_ready_replicas")),
    );
}
