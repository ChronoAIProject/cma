use super::*;
use layer2_core::SandboxId;
use mongodb::bson::Bson;

#[test]
fn fast_claim_docs_match_outbox_and_lease_schemas() {
    let origin = Origin {
        resource: DebtResource::Sandbox(SandboxId("sbx-fast-1".into())),
        sandbox_id: SandboxId("sbx-fast-1".into()),
        owner_id: SubjectId::new("acct:alice"),
        op_id: "create:sbx-fast-1".into(),
        op_fence: 3,
        write_fence: 4,
    };
    let claim_key = origin.key_tree().pool_claim_lease_key().to_string();
    let params = GuardClaimParams {
        pool_id: "pool-a",
        claim_key: &claim_key,
        claim_name: "claim-name-1",
        origin: &origin,
        is_prepared_refill: false,
        allow_cold_fallback_activation: false,
        now_ms: 1_700_000_000_000,
    };
    let (debt_key, debt_doc, lease_doc) = build_fast_claim_docs(&params).unwrap();
    assert_eq!(debt_doc.get_str("_id").unwrap(), debt_key);
    assert_eq!(debt_doc.get_str("debt_key").unwrap(), debt_key);
    assert_eq!(debt_doc.get_str("kind").unwrap(), "pool_claim_cleanup");
    assert_eq!(debt_doc.get_str("resource_kind").unwrap(), "sandbox");
    assert_eq!(debt_doc.get_str("status").unwrap(), "guard_pending");
    assert_eq!(debt_doc.get("op_fence"), Some(&Bson::Int64(3)));
    assert_eq!(
        debt_doc.get("shard_id"),
        Some(&Bson::Int32(i32::from(origin.shard_id())))
    );
    assert_eq!(debt_doc.get("attempts"), Some(&Bson::Int64(0)));
    assert_eq!(
        debt_doc.get("created_at_ms"),
        Some(&Bson::Int64(1_700_000_000_000))
    );
    assert_eq!(
        debt_doc.get("next_attempt_at_ms"),
        Some(&Bson::Int64(1_700_000_000_000))
    );
    assert_eq!(lease_doc.get_str("_id").unwrap(), claim_key);
    assert_eq!(lease_doc.get_str("pool_id").unwrap(), "pool-a");
    assert_eq!(lease_doc.get("op_fence"), Some(&Bson::Int64(3)));
}

#[test]
fn fast_claim_docs_reject_invalid_origin_or_control_chars_for_slow_fallback() {
    let bad_origin = Origin {
        resource: DebtResource::Sandbox(SandboxId("sbx-fast-1".into())),
        sandbox_id: SandboxId("sbx-fast-1".into()),
        owner_id: SubjectId::new("acct:alice"),
        op_id: "create:sbx-fast-1".into(),
        op_fence: 5,
        write_fence: 4,
    };
    let params = GuardClaimParams {
        pool_id: "pool-a",
        claim_key: "claim-key-1",
        claim_name: "claim-name-1",
        origin: &bad_origin,
        is_prepared_refill: false,
        allow_cold_fallback_activation: false,
        now_ms: 1_000,
    };
    assert!(build_fast_claim_docs(&params).is_none());
    assert!(!is_valid_nonempty("   "));
    assert!(!is_valid_nonempty("bad\nkey"));
}

#[test]
fn detached_home_authority_serializes_identical_home_receipt_compactly_and_round_trips() {
    use layer3_adapter::{
        HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
        HomeVolumeRequest,
    };

    let request = HomeVolumeRequest {
        volume_id: "vol-compact-1".into(),
        sandbox_id: "sbx-compact-1".into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "standard-rwo".into(),
            capacity_gib: 10,
            template_name: "tpl-default".into(),
            template_generation: "gen-1".into(),
        },
        scope: None,
    };
    let receipt = HomeVolumeReceipt {
        native_authority: None,
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: "home-cma-pool-1".into(),
        storage_generation: "pvc-uid-1".into(),
    };
    let authority = DetachedHomeAuthority {
        claim_name: "cma-claim-1".into(),
        claim_uid: "claim-uid-1".into(),
        sandbox_name: "cma-pool-1-abc".into(),
        sandbox_uid: "sbx-uid-1".into(),
        pvc_name: "home-cma-pool-1-abc".into(),
        pvc_uid: "pvc-uid-1".into(),
        pool_id: "pool-1".into(),
        image: "localhost:5000/cma-runtime@sha256:1111".into(),
        home_attachment: HomeVolumeAttachment {
            request,
            receipt: receipt.clone(),
        },
        home_receipt: receipt,
    };
    let encoded = mongodb::bson::serialize_to_document(&authority).unwrap();
    let receipt_doc = encoded.get_document("home_receipt").unwrap();
    assert_eq!(receipt_doc.get_str("volume_id").unwrap(), "vol-compact-1");
    assert_eq!(
        receipt_doc.get_str("storage_reference").unwrap(),
        "home-cma-pool-1"
    );
    let decoded: DetachedHomeAuthority = mongodb::bson::deserialize_from_document(encoded).unwrap();
    assert_eq!(decoded, authority);

    let mut legacy_compact = mongodb::bson::serialize_to_document(&authority).unwrap();
    legacy_compact.insert("home_receipt", doc! { "volume_id": "vol-compact-1" });
    let decoded_compact: DetachedHomeAuthority =
        mongodb::bson::deserialize_from_document(legacy_compact).unwrap();
    assert_eq!(decoded_compact, authority);
}
