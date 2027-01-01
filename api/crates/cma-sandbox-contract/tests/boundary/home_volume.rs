use crate::home_volume_policy::{origin, FixtureRequest};
use cma_runtime_wire::{
    home_volume::{HomeVolumeAttachment, HomeVolumeMode},
    runtime_failure::WireValueError,
};

const LEGACY: &str = concat!(
    r#"{"request":{"volume_id":"volume","sandbox_id":"sandbox","policy":{"storage_class":"storage","capacity_gib":1,"template_name":"seed","template_generation":"seed-uid"}},"#,
    r#""receipt":{"volume_id":"volume","request_sha256":"a922fdb286693a8002fef9c47eb2c247d00e7ce43f6793da80fe97292464eb6d","storage_reference":"home-example","storage_generation":"pvc-example"}}"#,
);

#[test]
fn legacy_home_attachment_keeps_its_bytes_and_identity() {
    let attachment: HomeVolumeAttachment<FixtureRequest> = serde_json::from_str(LEGACY).unwrap();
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
            Err(WireValueError::Rejected(
                "home storage receipt does not match its allocation".into()
            )),
        );
    }

    let mut broken = attachment;
    broken.receipt.request_sha256.clear();
    let expected =
        WireValueError::Rejected("home storage receipt does not match its allocation".into());
    assert_eq!(broken.validate_for("different"), Err(expected.clone()));
    assert_eq!(broken.identity(), Err(expected));

    let unknown = LEGACY.replace(r#""receipt":{"#, r#""receipt":{"unknown":true,"#);
    assert!(serde_json::from_str::<HomeVolumeAttachment<FixtureRequest>>(&unknown).is_err());
}

#[test]
fn native_home_attachment_keeps_the_original_receipt_and_provider_error() {
    let mut attachment: HomeVolumeAttachment<FixtureRequest> =
        serde_json::from_str(LEGACY).unwrap();
    attachment.request.policy.mode = HomeVolumeMode::NativeVctEmptyV1;
    attachment.request.policy.template_name.clear();
    attachment.request.policy.template_generation.clear();
    attachment.receipt.request_sha256 = attachment.request.computed_sha256();
    attachment.receipt.native_authority = Some(Box::new(origin(
        &attachment.request,
        attachment.receipt.storage_generation.clone(),
        Some(attachment.receipt.storage_reference.clone()),
    )));

    let encoded = serde_json::to_string(&attachment).unwrap();
    assert!(encoded.contains(r#""receipt":{"native_authority":{"claim":{"#));
    assert_eq!(
        serde_json::from_str::<HomeVolumeAttachment<FixtureRequest>>(&encoded).unwrap(),
        attachment
    );
    assert_eq!(attachment.validate_for("sandbox"), Ok(()));
    attachment
        .receipt
        .native_authority
        .as_mut()
        .unwrap()
        .claim
        .request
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

#[test]
fn native_wire_receipt_uses_the_original_assignment_and_storage_bytes() {
    use cma_sandbox_contract::home_volume::validate_native_receipt;

    let mut attachment: HomeVolumeAttachment<FixtureRequest> =
        serde_json::from_str(LEGACY).unwrap();
    attachment.request.policy.mode = HomeVolumeMode::NativeVctEmptyV1;
    attachment.request.policy.template_name.clear();
    attachment.request.policy.template_generation.clear();
    attachment.receipt.request_sha256 = attachment.request.computed_sha256();
    attachment.receipt.storage_reference = "home-sandbox".into();
    attachment.receipt.native_authority = Some(Box::new(origin(
        &attachment.request,
        attachment.receipt.storage_generation.clone(),
        None,
    )));
    assert_eq!(
        validate_native_receipt(&attachment.receipt, &attachment.request),
        Ok(())
    );

    attachment.receipt.storage_reference = "home-other".into();
    let authority =
        WireValueError::Rejected("native home authority does not match its allocation".into());
    assert_eq!(
        validate_native_receipt(&attachment.receipt, &attachment.request),
        Err(authority.clone())
    );

    let origin = attachment.receipt.native_authority.as_mut().unwrap();
    origin.claim.sandbox_name = None;
    assert_eq!(
        validate_native_receipt(&attachment.receipt, &attachment.request),
        Err(WireValueError::Rejected(
            "native home has no assigned Sandbox".into()
        ))
    );

    let origin = attachment.receipt.native_authority.as_mut().unwrap();
    origin.pvc_uid = "wrong-pvc".into();
    assert_eq!(
        validate_native_receipt(&attachment.receipt, &attachment.request),
        Err(authority)
    );
}

#[test]
fn only_a_named_sandbox_is_assigned() {
    use cma_sandbox_contract::assigned_home::assigned_sandbox_name;

    assert_eq!(assigned_sandbox_name(None), None);
    assert_eq!(assigned_sandbox_name(Some("sandbox-1")), Some("sandbox-1"));
    assert_eq!(assigned_sandbox_name(Some("Sandbox")), None);
    assert_eq!(assigned_sandbox_name(Some("sandbox-")), None);
}
