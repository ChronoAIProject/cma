use cma_runtime_wire::{
    home_volume::{HomeVolumeMode, HomeVolumeRequest},
    runtime_failure::WireValueError,
};
use cma_sandbox_contract::home_volume::{HomeVolumeAttachment, NativeHomeReceiptAuthority};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeOrigin {
    request: HomeVolumeRequest,
    pvc_uid: String,
    storage_reference: Option<String>,
}

impl NativeHomeReceiptAuthority for NativeOrigin {
    type Error = WireValueError;

    fn request(&self) -> &HomeVolumeRequest {
        &self.request
    }

    fn pvc_uid(&self) -> &str {
        &self.pvc_uid
    }

    fn storage_reference(&self) -> Result<String, Self::Error> {
        self.storage_reference
            .clone()
            .ok_or_else(|| WireValueError::Unavailable("original provider error".into()))
    }
}

const LEGACY: &str = concat!(
    r#"{"request":{"volume_id":"volume","sandbox_id":"sandbox","policy":{"storage_class":"storage","capacity_gib":1,"template_name":"seed","template_generation":"seed-uid"}},"#,
    r#""receipt":{"volume_id":"volume","request_sha256":"a922fdb286693a8002fef9c47eb2c247d00e7ce43f6793da80fe97292464eb6d","storage_reference":"home-example","storage_generation":"pvc-example"}}"#,
);

#[test]
fn legacy_home_attachment_keeps_its_bytes_and_identity() {
    let attachment: HomeVolumeAttachment<NativeOrigin> = serde_json::from_str(LEGACY).unwrap();
    assert_eq!(serde_json::to_string(&attachment).unwrap(), LEGACY);
    assert_eq!(
        attachment.identity().unwrap(),
        "Gsf2LXKDObnFoNjWpdth3kYrkA2pbwEzpr2hh2mLb44"
    );
    assert_eq!(attachment.validate_for("sandbox"), Ok(()));
    assert_eq!(
        attachment.validate_for("different"),
        Err(WireValueError::Rejected(
            "home storage belongs to another sandbox".into()
        )),
    );

    for (reference, generation) in [("", "pvc-example"), ("home-example", "")] {
        let mut invalid_identifier = attachment.clone();
        invalid_identifier.receipt.storage_reference = reference.into();
        invalid_identifier.receipt.storage_generation = generation.into();
        assert_eq!(
            invalid_identifier.validate_for("sandbox"),
            Err(WireValueError::Rejected("home storage receipt does not match its allocation".into())),
        );
    }

    let mut broken = attachment;
    broken.receipt.request_sha256.clear();
    let expected =
        WireValueError::Rejected("home storage receipt does not match its allocation".into());
    assert_eq!(broken.validate_for("different"), Err(expected.clone()));
    assert_eq!(broken.identity(), Err(expected));

    let unknown = LEGACY.replace(r#""receipt":{"#, r#""receipt":{"unknown":true,"#);
    assert!(serde_json::from_str::<HomeVolumeAttachment<NativeOrigin>>(&unknown).is_err());
}

#[test]
fn native_home_attachment_keeps_the_original_receipt_and_provider_error() {
    let mut attachment: HomeVolumeAttachment<NativeOrigin> = serde_json::from_str(LEGACY).unwrap();
    attachment.request.policy.mode = HomeVolumeMode::NativeVctEmptyV1;
    attachment.request.policy.template_name.clear();
    attachment.request.policy.template_generation.clear();
    attachment.receipt.request_sha256 = attachment.request.computed_sha256();
    attachment.receipt.native_authority = Some(Box::new(NativeOrigin {
        request: attachment.request.clone(),
        pvc_uid: attachment.receipt.storage_generation.clone(),
        storage_reference: Some(attachment.receipt.storage_reference.clone()),
    }));

    let encoded = serde_json::to_string(&attachment).unwrap();
    assert!(encoded.contains(r#""receipt":{"native_authority":{"request":{"#));
    assert_eq!(
        serde_json::from_str::<HomeVolumeAttachment<NativeOrigin>>(&encoded).unwrap(),
        attachment
    );
    assert_eq!(attachment.validate_for("sandbox"), Ok(()));
    attachment
        .receipt
        .native_authority
        .as_mut()
        .unwrap()
        .storage_reference = None;
    assert_eq!(
        attachment.validate_for("sandbox"),
        Err(WireValueError::Unavailable(
            "original provider error".into()
        )),
    );
    attachment
        .receipt
        .native_authority
        .as_mut()
        .unwrap()
        .pvc_uid = "changed".into();
    assert_eq!(
        attachment.validate_for("sandbox"),
        Err(WireValueError::Rejected(
            "native home authority does not match its allocation".into()
        )),
    );
}
