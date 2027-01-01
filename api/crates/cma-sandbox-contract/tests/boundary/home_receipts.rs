use cma_runtime_wire::{
    home_volume::{HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope},
    provider_finality::provider_request_digest,
    runtime_failure::WireValueError,
};
use cma_sandbox_contract::{
    home_finality::{HomeCleanupScope, HomeDeleteReceipt, HomeFinalityReceipt, HomeProvisionReceipt},
    home_volume::{HomeVolumeAttachment, HomeVolumeReceipt, NativeHomeReceiptAuthority},
};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct NativeOrigin {
    request: HomeVolumeRequest,
}

impl NativeHomeReceiptAuthority for NativeOrigin {
    type Error = WireValueError;

    fn request(&self) -> &HomeVolumeRequest {
        &self.request
    }

    fn pvc_uid(&self) -> &str {
        "pvc-example"
    }

    fn storage_reference(&self) -> Result<String, Self::Error> {
        Ok("home-example".into())
    }
}

#[test]
fn home_receipts_keep_original_order_and_wire_shape() {
    let scope = HomeVolumeScope::from_authority("fixture", &["one"]).unwrap();
    let request = HomeVolumeRequest {
        volume_id: "volume".into(),
        sandbox_id: "sandbox".into(),
        policy: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 1,
            template_name: "seed".into(),
            template_generation: "seed-uid".into(),
        },
        scope: Some(scope.clone()),
    };
    let attachment = HomeVolumeAttachment::<NativeOrigin> {
        request: request.clone(),
        receipt: HomeVolumeReceipt {
            native_authority: None,
            volume_id: request.volume_id.clone(),
            request_sha256: request.computed_sha256(),
            storage_reference: "home-example".into(),
            storage_generation: "pvc-example".into(),
        },
    };
    let original = HomeProvisionReceipt::new(
        scope.clone(),
        attachment.clone(),
        "create".into(),
        "1".into(),
        "a".repeat(64),
    );
    assert!(original.matches_original(&request, "create"));
    assert!(!original.matches_original(&request, "other-op"));
    let mut changed = request.clone();
    changed.volume_id = "another-volume".into();
    assert!(!original.matches_original(&changed, "create"));

    let other_scope = HomeVolumeScope::from_authority("fixture", &["two"]).unwrap();
    let bad_scope = HomeProvisionReceipt::new(
        other_scope.clone(),
        attachment.clone(),
        String::new(),
        String::new(),
        String::new(),
    );
    assert_eq!(
        bad_scope.validate(),
        Err(WireValueError::Rejected(
            "home creation receipt has another provider scope".into()
        )),
    );
    let mut invalid = attachment.clone();
    invalid.receipt.request_sha256.clear();
    let invalid_attachment = HomeProvisionReceipt::new(
        other_scope,
        invalid,
        String::new(),
        String::new(),
        String::new(),
    );
    assert_eq!(
        invalid_attachment.validate(),
        Err(WireValueError::Rejected(
            "home storage receipt does not match its allocation".into()
        )),
    );
    let mut native_home = attachment;
    native_home.request.policy.mode = HomeVolumeMode::NativeVctEmptyV1;
    native_home.request.policy.template_name.clear();
    native_home.request.policy.template_generation.clear();
    native_home.receipt.request_sha256 = native_home.request.computed_sha256();
    native_home.receipt.native_authority = Some(Box::new(NativeOrigin {
        request: native_home.request.clone(),
    }));
    let native = HomeProvisionReceipt::new(
        scope,
        native_home.clone(),
        "create".into(),
        "1".into(),
        "a".repeat(64),
    );
    assert_eq!(native.validate(), Ok(()));
    assert!(!native.matches_original(&native_home.request, "create"));

    let delete = HomeDeleteReceipt::new(original, "delete".into(), "2".into(), "b".repeat(64));
    let absence = HomeFinalityReceipt::absence_digest(&delete).unwrap();
    assert_eq!(
        absence,
        provider_request_digest(&("cma.namespaced-home-claim-absence.v1", &delete, 404_u16))
            .unwrap(),
    );
    let actual =
        HomeFinalityReceipt::new(delete.clone(), absence, HomeCleanupScope::NamespacedClaim);
    assert_eq!(actual.validate(), Ok(()));
    let encoded = serde_json::to_string(&actual).unwrap();
    assert!(encoded.starts_with("{\"delete\":{\"original\":{\"provider_scope\":"));
    assert!(encoded.ends_with(",\"cleanup_scope\":\"namespaced_claim\"}"));
    assert_eq!(
        serde_json::from_str::<HomeFinalityReceipt<NativeOrigin>>(&encoded).unwrap(),
        actual
    );
    let mut foreign = serde_json::to_value(&actual).unwrap();
    foreign["backing_absence"] = json!(true);
    assert!(serde_json::from_value::<HomeFinalityReceipt<NativeOrigin>>(foreign).is_err());

    let false_absence =
        HomeFinalityReceipt::new(delete, "c".repeat(64), HomeCleanupScope::NamespacedClaim);
    assert_eq!(
        false_absence.validate(),
        Err(WireValueError::Rejected(
            "home claim absence observation does not match its original acknowledgement".into(),
        )),
    );
    let invalid_delete =
        HomeDeleteReceipt::new(bad_scope, String::new(), String::new(), String::new());
    let invalid_finality = HomeFinalityReceipt::new(
        invalid_delete,
        String::new(),
        HomeCleanupScope::NamespacedClaim,
    );
    assert_eq!(
        invalid_finality.validate(),
        Err(WireValueError::Rejected(
            "home creation receipt has another provider scope".into()
        )),
    );
}
