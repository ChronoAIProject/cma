use layer3_adapter::{
    HomeVolumeReceipt,
    agent_sandbox::{NativePoolClaim, NativePoolHomeOrigin},
    observe_prepared_volume_receipt, same_prepared_volume_receipt,
};
use serde_json::json;

#[test]
fn retained_receipt_refuses_each_identity_change() {
    let same = |left: &HomeVolumeReceipt, right: &HomeVolumeReceipt| {
        same_prepared_volume_receipt(
            &observe_prepared_volume_receipt(left),
            &observe_prepared_volume_receipt(right),
        )
    };
    let original = HomeVolumeReceipt {
        volume_id: "volume".into(),
        request_sha256: "a".repeat(64),
        storage_reference: "home-member".into(),
        storage_generation: "pvc".into(),
        native_authority: None,
    };
    assert!(same(&original, &original));
    let changed: [fn(&mut HomeVolumeReceipt); 4] = [
        |receipt| receipt.volume_id.push_str("-other"),
        |receipt| receipt.request_sha256 = "b".repeat(64),
        |receipt| receipt.storage_reference.push_str("-other"),
        |receipt| receipt.storage_generation.push_str("-other"),
    ];
    for change in changed {
        let mut candidate = original.clone();
        change(&mut candidate);
        assert!(!same(&original, &candidate));
    }

    let policy = json!({"storage_class": "storage", "capacity_gib": 32});
    let claim: NativePoolClaim = serde_json::from_value(json!({
        "request": {
            "pool": {
                "spec": {
                    "image": {"uri": "runtime", "labels": {}},
                    "cpu_millis": 1000,
                    "memory_mib": 2048,
                    "home": policy
                },
                "pod_policy": {
                    "service_account": "service",
                    "image_pull_secrets": []
                },
                "name": "pool",
                "uid": "pool-uid",
                "template_name": "template",
                "template_uid": "template-uid",
                "config_sha256": "c".repeat(64)
            },
            "home": {"volume_id": "volume", "sandbox_id": "sandbox", "policy": policy},
            "runtime_generation": 11
        },
        "name": "claim",
        "uid": "claim-uid",
        "resource_version": "17",
        "sandbox_name": "member"
    }))
    .unwrap();
    let with_authority = HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin::new(
            claim,
            "member-uid".into(),
            "pvc-uid".into(),
        ))),
        ..original.clone()
    };
    assert!(same(&with_authority, &with_authority));
    assert!(!same(&original, &with_authority));
    assert!(!same(&with_authority, &original));
    let changed_authority: [fn(&mut NativePoolHomeOrigin); 7] = [
        |origin| origin.sandbox_uid.push_str("-other"),
        |origin| origin.pvc_uid.push_str("-other"),
        |origin| origin.claim.name.push_str("-other"),
        |origin| origin.claim.uid.push_str("-other"),
        |origin| origin.claim.resource_version = "18".into(),
        |origin| origin.claim.sandbox_name = None,
        |origin| origin.claim.request.runtime_generation += 1,
    ];
    for change in changed_authority {
        let mut candidate = with_authority.clone();
        change(candidate.native_authority.as_deref_mut().unwrap());
        assert_ne!(candidate, with_authority);
        assert!(!same(&with_authority, &candidate));
    }
}
