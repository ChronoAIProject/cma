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
    assert_eq!(scope.as_str(), serde_json::to_value(&scope).unwrap().as_str().unwrap());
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
