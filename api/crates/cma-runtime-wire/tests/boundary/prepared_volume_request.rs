use cma_runtime_wire::{
    home_request_equality::same_volume_request,
    home_volume::{HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope},
};

#[test]
fn keeps_provider_and_every_retained_identity_field() {
    let scope = HomeVolumeScope::from_authority("native", &["cluster-a"]).unwrap();
    let original = HomeVolumeRequest {
        sandbox_id: "sandbox".into(),
        volume_id: "volume".into(),
        policy: HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: "template".into(),
            template_generation: "original".into(),
        },
        scope: Some(scope.clone()),
    };
    assert_eq!(
        scope.as_str(),
        serde_json::to_value(&scope).unwrap().as_str().unwrap()
    );
    assert!(same_volume_request(&original, &original));
    let mut other = original.clone();
    other.policy.capacity_gib += 1;
    assert!(!same_volume_request(&original, &other));
    other = original.clone();
    other.scope = None;
    assert!(!same_volume_request(&original, &other));
    other.scope = Some(HomeVolumeScope::from_authority("native", &["cluster-b"]).unwrap());
    assert!(!same_volume_request(&original, &other));
}

#[test]
fn home_request_refuses_policy_scope_and_lineage_in_order() {
    use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy, HomeVolumeRequest};

    let mut request = HomeVolumeRequest {
        volume_id: String::new(),
        sandbox_id: "sandbox".into(),
        scope: Some(serde_json::from_str("\"wrong-scope\"").unwrap()),
        policy: HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "storage".into(),
            capacity_gib: 0,
            template_name: "seed".into(),
            template_generation: "generation".into(),
        },
    };
    let expect = |request: &HomeVolumeRequest, detail: &str| {
        assert_eq!(
            request.validate(),
            Err(cma_runtime_wire::runtime_failure::WireValueError::Rejected(
                detail.into()
            ))
        );
    };
    expect(&request, "home storage policy is invalid");
    request.policy.capacity_gib = 1_024;
    expect(&request, "home provider scope is invalid");
    request.scope = None;
    expect(&request, "home allocation lineage is invalid");
    request.volume_id = "volume".into();
    assert!(request.validate().is_ok());
}

#[test]
fn both_native_modes_keep_controller_storage() {
    use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy};

    for (mode, native) in [
        (HomeVolumeMode::LegacySnapshot, false),
        (HomeVolumeMode::NativeVctEmptyV1, true),
        (HomeVolumeMode::NativeVctFullHomeV2, true),
    ] {
        let policy = HomeVolumePolicy {
            mode,
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: String::new(),
            template_generation: String::new(),
        };
        assert_eq!(policy.is_native_vct(), native);
    }
}
