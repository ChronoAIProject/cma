use cma_runtime_wire::home_request_equality::RetainedHomeRequest;
use cma_sandbox_domain::background_checkpoint_records::{
    background_checkpoint_preserved, SandboxBackgroundCheckpoint,
};
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct FixtureRequest(String);

impl RetainedHomeRequest for FixtureRequest {
    fn matches_retained_request(&self, other: &Self) -> bool {
        self == other
    }
}

#[test]
fn ordinary_save_requires_the_entire_retained_background_checkpoint() {
    let stored = json!({
        "started_at": "original-time",
        "plan": {
            "snapshot": {
                "capture_id": "capture", "epoch": 7, "snapshot_class": "class",
                "home": {
                    "request": {"volume_id": "home", "sandbox_id": "sandbox", "policy": {"storage_class": "storage", "capacity_gib": 30}},
                    "receipt": {"volume_id": "home", "request_sha256": "request", "storage_reference": "stored", "storage_generation": "two"},
                },
            },
            "runtime": {"runtime_id": "runtime", "runtime_version": "image", "provision_generation": 3, "bound_at": "exact-time"},
            "conversations": [], "image": "original-image",
        },
        "progress": {"snapshot": null, "view": null, "job": null, "uploaded": null, "published": false, "cancelled": false},
        "work": {"ready_at": "original-time", "next_fence": 1, "attempts": 0},
    });
    let prior: SandboxBackgroundCheckpoint<FixtureRequest> =
        serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(serde_json::to_value(&prior).unwrap(), stored);
    assert!(background_checkpoint_preserved(
        Some(&prior),
        Some(&prior.clone())
    ));
    assert!(!background_checkpoint_preserved(Some(&prior), None));
    assert!(!background_checkpoint_preserved(None, Some(&prior)));
    assert!(background_checkpoint_preserved::<FixtureRequest>(
        None, None
    ));
    for (path, value) in [
        ("/started_at", json!("other-time")),
        ("/plan/image", json!("other-image")),
        ("/progress/cancelled", json!(true)),
        ("/work/next_fence", json!(2)),
    ] {
        let mut changed = stored.clone();
        *changed.pointer_mut(path).unwrap() = value;
        let next = serde_json::from_value(changed).unwrap();
        assert_ne!(prior, next, "{path}");
        assert!(
            !background_checkpoint_preserved(Some(&prior), Some(&next)),
            "{path}"
        );
    }
}
