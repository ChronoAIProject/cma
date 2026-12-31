use cma_sandbox_adapter::{
    home_snapshot_view_identity::{
        desired_home_view, observe_home_view, validate_home_view, HomeViewClaimInputs,
        HomeViewObservationError,
    },
    home_snapshot_view_policy::{distinct_home_view_name, home_view_name_prefix},
};
use serde_json::json;

fn desired(
    source: &str,
) -> Result<
    k8s_openapi::api::core::v1::PersistentVolumeClaim,
    cma_sandbox_adapter::home_snapshot_view_identity::InvalidHomeView,
> {
    desired_home_view(HomeViewClaimInputs {
        namespace: "fixture",
        controller: "controller",
        digest: &"a".repeat(64),
        source_pvc: source,
        request_json: "{}",
        storage_class: "storage",
        capacity_gib: 2,
        snapshot_reference: "snapshot",
    })
}

#[test]
fn home_view_name_needs_52_digest_bytes() {
    assert!(home_view_name_prefix(&[1; 51]).is_none());
    assert_eq!(home_view_name_prefix(&[1; 52]), Some(&[1; 52][..]));
    let digest = [b'a'; 64];
    assert_eq!(home_view_name_prefix(&digest), Some(&digest[..52]));
}

#[test]
fn home_view_never_reuses_the_source_pvc() {
    let name = format!("cma-view-{}", "a".repeat(52));
    assert!(!distinct_home_view_name(&name, &name));
    assert!(desired(&name).is_err());
    assert!(desired("source-pvc").is_ok());
}

#[test]
fn home_view_binding_uses_the_original_phase_and_volume() {
    let mut view = serde_json::to_value(desired("source").unwrap()).unwrap();
    for (phase, name, bound, conflict) in [
        (None, None, None, false),
        (Some("Pending"), Some("already-present"), None, false),
        (Some("Lost"), Some("volume"), None, true),
        (Some("Bound"), None, None, true),
        (Some("Bound"), Some(""), None, true),
        (Some("Bound"), Some("leading\u{85}control"), None, true),
        (Some("Bound"), Some("trailing\u{a0}"), None, true),
        (Some("Bound"), Some("ordinary"), Some("ordinary"), false),
    ] {
        view["status"] = json!({"phase": phase});
        view["spec"]["volumeName"] = json!(name);
        let observed = serde_json::from_value(view.clone()).unwrap();
        match observe_home_view(&observed) {
            Ok(value) => {
                assert!(!conflict);
                assert_eq!(value, bound);
            }
            Err(error) => assert!(conflict && matches!(error, HomeViewObservationError::Conflict)),
        }
    }
    view["metadata"]["deletionTimestamp"] = json!("2026-12-31T00:00:00Z");
    view["status"]["phase"] = json!("Lost");
    let observed = serde_json::from_value(view).unwrap();
    assert!(matches!(
        observe_home_view(&observed),
        Err(HomeViewObservationError::Releasing)
    ));
}

#[test]
fn home_view_keeps_exact_provider_custody() {
    let expected = desired("source").unwrap();
    let mut value = serde_json::to_value(&expected).unwrap();
    value["metadata"]["uid"] = json!("view-generation");
    let actual = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(
        validate_home_view(&expected, &actual, "controller", || Ok::<_, ()>(())).unwrap(),
        "view-generation"
    );
    for (path, field, change) in [
        ("/metadata", "namespace", json!("other")),
        (
            "/metadata",
            "ownerReferences",
            json!([{"apiVersion":"v1","kind":"Pod","name":"other","uid":"owner"}]),
        ),
        (
            "/metadata/annotations",
            "cma/home-view-request-sha256",
            json!("changed"),
        ),
        ("/spec", "volumeMode", json!("Block")),
        ("/spec/resources/requests", "storage", json!("2048Mi")),
        ("/spec", "selector", json!({})),
        (
            "/spec",
            "dataSourceRef",
            json!({"apiGroup":"snapshot.storage.k8s.io","kind":"VolumeSnapshot","name":"snapshot","namespace":"other"}),
        ),
    ] {
        let mut changed = value.clone();
        changed
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert(field.into(), change);
        let observed = serde_json::from_value(changed).unwrap();
        assert!(
            validate_home_view(&expected, &observed, "controller", || Ok::<_, ()>(())).is_err(),
            "{path}/{field}"
        );
    }
}
