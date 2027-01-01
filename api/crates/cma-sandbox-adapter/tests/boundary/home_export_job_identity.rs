use cma_sandbox_adapter::{
    home_export_job_shape::{
        export_shapes_match, home_claim_mode_tag, ExportShapeField as Field, HomeClaimMode,
    },
    home_export_phase::ExportPhase,
    home_snapshot_job_identity::{export_pod_phase, validate_export_pod, ExportIdentityError},
    home_snapshot_job_spec::{desired_export_pod, HomeExportJobInputs},
};
use k8s_openapi::api::core::v1::Pod;
use serde_json::json;

#[test]
fn snapshot_export_shape_preserves_typed_fields() {
    assert_eq!(home_claim_mode_tag(HomeClaimMode::LegacySnapshot), 0);
    assert_eq!(home_claim_mode_tag(HomeClaimMode::NativeVctEmpty), 1);
    assert_eq!(home_claim_mode_tag(HomeClaimMode::NativeVctFullHome), 2);
    let original = [
        Field::Presence(true),
        Field::Count(2),
        Field::Text("01"),
        Field::Unsigned(1),
    ];
    assert!(export_shapes_match(&original, &original));
    assert!(!export_shapes_match(&original, &original[..3]));
    let mut different = original;
    different.swap(0, 1);
    assert!(!export_shapes_match(&original, &different));
    assert!(!export_shapes_match(
        &[Field::UnsupportedPresence(true)],
        &[Field::UnsupportedPresence(true)]
    ));
}

#[test]
fn snapshot_export_manifest_keeps_expected_identity_and_isolation() {
    let desired = desired_export_pod(HomeExportJobInputs {
        namespace: "ns",
        controller: "ctl",
        image: "example.invalid/image",
        digest: &"a".repeat(64),
        volume_reference: "private-view",
        request_json: "{}",
        export_json: "{}",
    })
    .unwrap();
    assert!(validate_export_pod(&desired, &desired, "ctl", || Ok::<_, ()>(())).is_ok());

    let original = serde_json::to_value(&desired).unwrap();
    for (path, value) in [
        ("/metadata/namespace", json!("elsewhere")),
        (
            "/metadata/labels/cma~1home-export-managed-by",
            json!("other"),
        ),
        ("/metadata/annotations/cma~1home-export-input", json!("{ }")),
        ("/spec/restartPolicy", json!(null)),
        ("/spec/terminationGracePeriodSeconds", json!(null)),
        ("/spec/automountServiceAccountToken", json!(null)),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = value;
        let observed = serde_json::from_value(changed).unwrap();
        assert!(
            matches!(
                validate_export_pod(&desired, &observed, "ctl", || Ok::<_, ()>(())),
                Err(ExportIdentityError::Refused)
            ),
            "{path}"
        );
    }
}

#[test]
fn snapshot_export_phase_uses_complete_provider_observations() {
    let status = |name, state| {
        json!({
            "name": name, "state": state, "ready": true,
            "image": "image", "imageID": "hash", "restartCount": 0,
        })
    };
    let mut ready = json!({"status": {"phase":"Running",
        "initContainerStatuses":[status("export", json!({"terminated":{"exitCode":0}}))],
        "containerStatuses":[status("transfer", json!({"running":{}}))],
    }});
    let observed = |value| export_pod_phase(&serde_json::from_value::<Pod>(value).unwrap());
    assert!(matches!(observed(ready.clone()), ExportPhase::Ready));
    ready["status"]["initContainerStatuses"]
        .as_array_mut()
        .unwrap()
        .push(status("export", json!({"terminated":{"exitCode":0}})));
    assert!(matches!(observed(ready.clone()), ExportPhase::Invalid));
    ready["status"]["phase"] = json!("Unknown");
    assert!(matches!(observed(ready), ExportPhase::Failed));
}
