use cma_core_store::create_rollback::DetachedHomeAuthority;
use mongodb::bson::doc;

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
        mongodb::bson::deserialize_from_document(legacy_compact.clone()).unwrap();
    assert_eq!(decoded_compact, authority);

    legacy_compact.insert("home_receipt", doc! { "volume_id": "vol-other" });
    let error = mongodb::bson::deserialize_from_document::<DetachedHomeAuthority>(legacy_compact)
        .unwrap_err();
    assert!(error
        .to_string()
        .contains("compact home_receipt volume_id disagrees with home_attachment.receipt"));
}
