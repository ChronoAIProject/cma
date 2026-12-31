use cma_runtime_wire::{
    agent_sandbox::pool::home_origin::NativePoolHomeOrigin,
    home_volume::{HomeVolumeAttachment, HomeVolumeReceipt},
};

#[derive(Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct RecordedRequest {
    runtime_generation: u64,
}

#[test]
fn retained_home_keeps_provider_bytes_and_optional_authority() {
    const LEGACY: &str = r#"{"volume_id":"home","request_sha256":"digest","storage_reference":"home-legacy","storage_generation":"generation"}"#;
    let legacy: HomeVolumeReceipt<RecordedRequest> = serde_json::from_str(LEGACY).unwrap();
    assert!(legacy.native_authority.is_none());
    assert_eq!(serde_json::to_string(&legacy).unwrap(), LEGACY);

    const NATIVE: &str = r#"{"request":{"volume_id":"home","sandbox_id":"sb","policy":{"mode":"native_vct_empty_v1","storage_class":"standard","capacity_gib":4,"template_name":"seed","template_generation":"g"}},"receipt":{"native_authority":{"claim":{"request":{"runtime_generation":19},"name":"claim","uid":"c","resource_version":"002","sandbox_name":"sb"},"sandbox_uid":"s","pvc_uid":"v"},"volume_id":"home","request_sha256":"digest","storage_reference":"home-sb","storage_generation":"v"}}"#;
    let home: HomeVolumeAttachment<RecordedRequest> = serde_json::from_str(NATIVE).unwrap();
    let origin = home.receipt.native_authority.as_deref().unwrap();
    assert_eq!(origin.claim.request.runtime_generation, 19);
    assert_eq!(origin.claim.resource_version, "002");
    assert_eq!(origin.sandbox_uid, "s");
    assert_eq!(origin.pvc_uid, home.receipt.storage_generation);
    assert_eq!(serde_json::to_string(&home).unwrap(), NATIVE);

    let mut extra = serde_json::to_value(&home).unwrap();
    extra["receipt"]["native_authority"]["unknown"] = false.into();
    assert!(serde_json::from_value::<HomeVolumeAttachment<RecordedRequest>>(extra).is_err());
    assert!(serde_json::from_str::<NativePoolHomeOrigin<u64>>("{}").is_err());
    assert!(serde_json::from_str::<HomeVolumeReceipt<u64>>("{}").is_err());
}
