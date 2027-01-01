use cma_sandbox_adapter::home_export_job_shape::HomeClaimMode;
use cma_sandbox_adapter::home_volume_identity_policy::{
    home_claim_mode_allowed, home_claim_origin_matches, home_claim_policy_allowed,
    home_claim_scope_allowed, home_controller_label_allowed, qualified_home_claim_uid,
};

#[test]
fn home_controller_keeps_kubernetes_label_shape() {
    for label in ["Controller_A.2", "a", &"a".repeat(63)] {
        assert!(home_controller_label_allowed(label.as_bytes()), "{label}");
        assert!(home_claim_scope_allowed(b"cma-test", label.as_bytes()));
        assert!(!home_claim_scope_allowed(b"cma.test", label.as_bytes()));
    }
    for label in ["", "_Controller", "Controller.", "a/b", &"a".repeat(64)] {
        assert!(!home_controller_label_allowed(label.as_bytes()), "{label}");
        assert!(!home_claim_scope_allowed(b"cma-test", label.as_bytes()));
    }
}

#[test]
fn home_claim_requires_original_uid_and_request_label() {
    assert!(home_claim_origin_matches(
        "uid",
        "digest",
        Some("uid"),
        Some("digest")
    ));
    assert!(!home_claim_origin_matches(
        "uid",
        "digest",
        Some("other"),
        Some("digest")
    ));
    assert!(!home_claim_origin_matches(
        "uid",
        "digest",
        Some("uid"),
        Some("other")
    ));
    assert!(!home_claim_origin_matches(
        "uid",
        "digest",
        Some("uid"),
        None
    ));
    assert_eq!(qualified_home_claim_uid(Some("uid")), Some("uid"));
    assert_eq!(qualified_home_claim_uid(Some("")), None);
    assert_eq!(qualified_home_claim_uid(None), None);
}

#[test]
fn home_claim_keeps_the_legacy_policy() {
    assert!(home_claim_mode_allowed(HomeClaimMode::LegacySnapshot));
    assert!(!home_claim_mode_allowed(HomeClaimMode::NativeVctEmpty));
    assert!(!home_claim_mode_allowed(HomeClaimMode::NativeVctFullHome));
    assert!(home_claim_policy_allowed(
        HomeClaimMode::LegacySnapshot,
        b"fast",
        b"seed"
    ));
    assert!(!home_claim_policy_allowed(
        HomeClaimMode::LegacySnapshot,
        b"fast.storage",
        b"seed"
    ));
    assert!(!home_claim_policy_allowed(
        HomeClaimMode::LegacySnapshot,
        b"fast",
        b"Seed"
    ));
    assert!(!home_claim_policy_allowed(
        HomeClaimMode::NativeVctEmpty,
        b"fast",
        b"seed"
    ));
    assert!(!home_claim_policy_allowed(
        HomeClaimMode::NativeVctFullHome,
        b"fast",
        b"seed"
    ));
}

#[test]
fn claim_consults_the_typed_request_and_exact_storage() {
    use cma_runtime_wire::home_volume::HomeVolumeRequest;
    use cma_sandbox_adapter::home_volume_identity::{
        desired_home_claim, validate_home_claim_identity, validate_home_claim_storage,
        HomeClaimInputs,
    };
    use k8s_openapi::api::core::v1::{PersistentVolumeClaim, TypedObjectReference};

    const RECORD: &str = r#"{"volume_id":"volume-one","sandbox_id":"sandbox-one","policy":{"storage_class":"fast","capacity_gib":64,"template_name":"empty-home","template_generation":"generation-one"}}"#;

    let request: HomeVolumeRequest = serde_json::from_str(RECORD).unwrap();
    let desired = desired_home_claim(HomeClaimInputs {
        namespace: "cma-test",
        controller: "Controller_A.2",
        name: "original-home",
        storage_class: "fast",
        capacity_gib: 64,
        template_name: "empty-home",
        request_json: RECORD,
        request_digest: "fixture-digest",
    })
    .unwrap();
    assert_eq!(
        desired.metadata.annotations.as_ref().unwrap()["cma/home-allocation"],
        RECORD
    );

    let mut observed: PersistentVolumeClaim = desired.clone();
    observed.metadata.uid = Some("disk-one".into());
    let spec = observed.spec.as_mut().unwrap();
    spec.volume_mode = None;
    spec.data_source_ref = Some(TypedObjectReference {
        api_group: Some("snapshot.storage.k8s.io".into()),
        kind: "VolumeSnapshot".into(),
        name: "empty-home".into(),
        namespace: Some("cma-test".into()),
    });
    assert!(validate_home_claim_storage(&desired, &observed).is_ok());
    assert_eq!(
        validate_home_claim_identity(&desired, &observed, &request).unwrap(),
        "disk-one"
    );

    let mut foreign = observed.clone();
    foreign.metadata.namespace = Some("foreign".into());
    assert!(validate_home_claim_storage(&desired, &foreign).is_err());
    let mut changed_capacity = observed.clone();
    changed_capacity
        .spec
        .as_mut()
        .unwrap()
        .resources
        .as_mut()
        .unwrap()
        .requests
        .as_mut()
        .unwrap()
        .get_mut("storage")
        .unwrap()
        .0 = "65Gi".into();
    assert!(validate_home_claim_storage(&desired, &changed_capacity).is_err());
    let mut wrong_digest = observed.clone();
    wrong_digest
        .metadata
        .annotations
        .as_mut()
        .unwrap()
        .insert("cma/home-request-sha256".into(), "other-digest".into());
    assert!(validate_home_claim_identity(&desired, &wrong_digest, &request).is_err());
    let mut owned = observed.clone();
    owned.metadata.owner_references = Some(vec![serde_json::from_value(serde_json::json!({
        "apiVersion": "v1", "kind": "Pod", "name": "other", "uid": "other"
    }))
    .unwrap()]);
    assert!(validate_home_claim_identity(&desired, &owned, &request).is_err());

    let source = observed
        .spec
        .as_mut()
        .unwrap()
        .data_source_ref
        .as_mut()
        .unwrap();
    source.namespace = Some("foreign".into());
    assert!(validate_home_claim_storage(&desired, &observed).is_err());

    let stored = observed.metadata.annotations.as_mut().unwrap();
    stored.insert(
        "cma/home-allocation".into(),
        RECORD.replace("sandbox-one", "sandbox-two"),
    );
    assert!(validate_home_claim_identity(&desired, &observed, &request).is_err());
}

#[test]
fn raw_home_modes_keep_route_and_tag() {
    use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy};
    use cma_sandbox_adapter::{
        home_export_job_shape::ExportShapeField,
        home_volume_identity::{home_policy_fields, project_home_claim_mode},
    };
    let policy = |mode| HomeVolumePolicy {
        mode,
        storage_class: "fast".into(),
        capacity_gib: 64,
        template_name: "seed".into(),
        template_generation: "generation".into(),
    };
    for (mode, tag) in [
        (HomeVolumeMode::LegacySnapshot, 0),
        (HomeVolumeMode::NativeVctEmptyV1, 1),
        (HomeVolumeMode::NativeVctFullHomeV2, 2),
    ] {
        let projected = project_home_claim_mode(mode);
        assert!(matches!(
            (mode, projected),
            (
                HomeVolumeMode::LegacySnapshot,
                HomeClaimMode::LegacySnapshot
            ) | (
                HomeVolumeMode::NativeVctEmptyV1,
                HomeClaimMode::NativeVctEmpty
            ) | (
                HomeVolumeMode::NativeVctFullHomeV2,
                HomeClaimMode::NativeVctFullHome
            )
        ));
        assert!(
            matches!(home_policy_fields(&policy(mode))[0], ExportShapeField::Unsigned(actual) if actual == tag)
        );
    }
}
