use cma_sandbox_domain::background_checkpoint_records::{
    same_background_checkpoint_progress, SandboxBackgroundCheckpointProgress,
};
use serde_json::json;

#[test]
fn ordinary_save_keeps_exact_progress_observations() {
    let stored = json!({
        "published": false, "cancelled": false,
        "snapshot": {
            "receipt": {"capture_id": "capture", "request_sha256": "request", "snapshot_reference": "snapshot", "snapshot_generation": "one"},
            "captured_at": "exact-time", "ready": true,
        },
        "view": {
            "receipt": {"request_sha256": "view-request", "volume_reference": "volume", "volume_generation": "two"},
            "bound_volume": "volume",
        },
        "job": {
            "receipt": {"request_sha256": "job-request", "pod_reference": "pod", "pod_generation": "three"},
            "view": {
                "receipt": {"request_sha256": "view-request", "volume_reference": "volume", "volume_generation": "two"},
                "bound_volume": "volume",
            },
            "phase": "ready",
        },
        "uploaded": {
            "request_sha256": "upload-request",
            "checkpoint": {"epoch": 7, "object_reference": "checkpoint", "sha256": "digest", "writers": "resumed"},
            "archive_bytes": 11,
            "conversations": [],
        },
    });
    let before: SandboxBackgroundCheckpointProgress =
        serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(serde_json::to_value(&before).unwrap(), stored);
    assert!(same_background_checkpoint_progress(
        &before,
        &before.clone()
    ));
    for (pointer, changed) in [
        ("/snapshot", json!(null)),
        ("/snapshot/captured_at", json!("other-time")),
        ("/view", json!(null)),
        ("/view/bound_volume", json!(null)),
        ("/job", json!(null)),
        ("/job/phase", json!("failed")),
        ("/uploaded", json!(null)),
        ("/uploaded/archive_bytes", json!(12)),
        ("/published", json!(true)),
        ("/cancelled", json!(true)),
    ] {
        let mut altered = stored.clone();
        *altered.pointer_mut(pointer).unwrap() = changed;
        let after: SandboxBackgroundCheckpointProgress = serde_json::from_value(altered).unwrap();
        assert_ne!(before, after, "{pointer}");
        assert!(
            !same_background_checkpoint_progress(&before, &after),
            "{pointer}"
        );
    }
}
