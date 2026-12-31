use cma_sandbox_adapter::{
    home_snapshot_identity::{
        desired_home_snapshot, observed_home_snapshot, validate_home_snapshot, HomeSnapshotInputs,
        HomeSnapshotStatusError,
    },
    home_snapshot_identity_policy::home_snapshot_class_allowed,
};
use kube::api::DynamicObject;
use serde_json::json;

fn snapshot() -> DynamicObject {
    let mut object = desired_home_snapshot(HomeSnapshotInputs {
        namespace: "fixture",
        controller: "controller",
        name: "capture",
        digest: "digest",
        class: "class",
        source_pvc: "source",
        request_json: "{}",
    })
    .unwrap();
    object.metadata.uid = Some("original".into());
    object
}

#[test]
fn snapshot_class_keeps_its_exact_character_rules() {
    assert!(home_snapshot_class_allowed(b"class-0"));
    for value in ["class-", "-class", "class.name", "Class", "caf\u{e9}"] {
        assert!(!home_snapshot_class_allowed(value.as_bytes()));
    }
}

#[test]
fn snapshot_rejects_extra_provider_spec_fields() {
    let expected = snapshot();
    let check = |actual: &DynamicObject| {
        validate_home_snapshot(&expected, actual, "controller", || Ok::<_, ()>(()))
            .map(str::to_owned)
    };
    assert_eq!(check(&expected).unwrap(), "original");
    let mut nested = expected.clone();
    nested.data["spec"]["source"]["volumeSnapshotContentName"] = json!("extra");
    assert!(check(&nested).is_err());
    let mut top = expected.clone();
    top.data["spec"]["extra"] = json!(true);
    assert!(check(&top).is_err());
}

#[test]
fn snapshot_status_keeps_removal_and_failure_precedence() {
    let mut object = snapshot();
    object.data["status"] = json!({"error":{},"creationTime":42,"readyToUse":true});
    assert!(matches!(
        observed_home_snapshot(&object),
        Err(HomeSnapshotStatusError::CaptureFailed)
    ));
    object.metadata.deletion_timestamp =
        serde_json::from_value(json!("2026-12-31T00:00:00Z")).unwrap();
    assert!(matches!(
        observed_home_snapshot(&object),
        Err(HomeSnapshotStatusError::Releasing)
    ));
}

#[test]
fn snapshot_status_keeps_exact_capture_evidence() {
    let mut object = snapshot();
    let original = "2026-12-31T00:00:00.000+00:00";
    object.data["status"] = json!({
        "creationTime":original,
        "readyToUse":true,
        "boundVolumeSnapshotContentName":"content",
    });
    let ready = observed_home_snapshot(&object).unwrap();
    assert_eq!(ready.captured_at, Some(original));
    assert!(ready.ready);
    for (field, malformed) in [
        ("creationTime", json!(null)),
        ("creationTime", json!("invalid")),
        ("boundVolumeSnapshotContentName", json!("")),
        ("readyToUse", json!("true")),
    ] {
        let mut bad = object.clone();
        bad.data["status"][field] = malformed;
        assert!(matches!(
            observed_home_snapshot(&bad),
            Err(HomeSnapshotStatusError::Conflict)
        ));
    }
}
