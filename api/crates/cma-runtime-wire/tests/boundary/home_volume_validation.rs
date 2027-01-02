use cma_runtime_wire::home_volume::{
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope,
};
use cma_runtime_wire::runtime_failure::WireValueError;

#[test]
fn home_volume_validation_preserves_raw_order_and_policy() {
    let mut request = HomeVolumeRequest {
        volume_id: "volume".into(),
        sandbox_id: "sandbox".into(),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "storage".into(),
            capacity_gib: 1_024,
            template_name: "template".into(),
            template_generation: "generation".into(),
        },
        scope: Some(HomeVolumeScope::from_authority("fixture", &["scope"]).unwrap()),
    };
    assert!(request.validate().is_ok());
    request.scope = Some(serde_json::from_value(serde_json::json!("malformed")).unwrap());
    request.volume_id.clear();
    request.policy.capacity_gib = 1_025;
    assert_eq!(
        request.validate(),
        Err(WireValueError::Rejected(
            "home storage policy is invalid".into()
        ))
    );
    request.policy.capacity_gib = 1_024;
    assert_eq!(
        request.validate(),
        Err(WireValueError::Rejected(
            "home provider scope is invalid".into()
        ))
    );
    request.scope = None;
    assert_eq!(
        request.validate(),
        Err(WireValueError::Rejected(
            "home allocation lineage is invalid".into()
        ))
    );
    request.volume_id = "volume".into();
    request.policy.mode = HomeVolumeMode::NativeVctEmptyV1;
    assert!(request.validate().is_err());
    request.policy.template_name.clear();
    request.policy.template_generation.clear();
    assert!(request.validate().is_ok());
    request.policy.mode = HomeVolumeMode::NativeVctFullHomeV2;
    assert!(request.validate().is_ok());
    request.policy.mode = HomeVolumeMode::LegacySnapshot;
    assert!(request.validate().is_err());
}
