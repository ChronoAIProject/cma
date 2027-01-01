use cma_sandbox_adapter::home_snapshot_job_spec::{desired_export_pod, HomeExportJobInputs};
use serde_json::json;

#[test]
fn home_export_pod_keeps_the_exact_name_and_projected_annotations() {
    let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let image = format!("snapshot/export@sha256:{digest}");
    let request_json = r#"{"attempt":1,"export":{"captured_at":"2026-12-31T21:00:00.00+08:00"}}"#;
    let export_json = r#"{"captured_at":"2026-12-31T21:00:00.00+08:00"}"#;
    let pod = desired_export_pod(HomeExportJobInputs {
        namespace: "cma-test",
        controller: "deployment",
        image: &image,
        digest,
        volume_reference: "home-view-claim",
        request_json,
        export_json,
    })
    .unwrap();
    let manifest = serde_json::to_value(pod).unwrap();
    assert_eq!(
        manifest["metadata"]["name"],
        "cma-export-0123456789abcdef0123456789abcdef0123456789abcdef"
    );
    assert_eq!(manifest["metadata"]["namespace"], "cma-test");
    assert_eq!(
        manifest["metadata"]["labels"],
        json!({
            "cma/home-export-managed-by": "deployment", "app.kubernetes.io/name": "cma-snapshot-export",
        })
    );
    assert_eq!(
        manifest["metadata"]["annotations"],
        json!({
            "cma/home-export-digest": digest,
            "cma/home-export-request": request_json,
            "cma/home-export-input": export_json,
        })
    );
    assert_eq!(
        manifest["spec"]["volumes"][0]["persistentVolumeClaim"],
        json!({"claimName": "home-view-claim", "readOnly": true})
    );
    assert_eq!(
        manifest["spec"]["initContainers"][0]["image"],
        image.as_str()
    );
    assert_eq!(manifest["spec"]["containers"][0]["image"], image.as_str());
    assert_eq!(
        manifest["spec"]["containers"][0]["volumeMounts"][0]["readOnly"],
        true
    );
    assert_eq!(manifest["spec"]["automountServiceAccountToken"], false);
}
