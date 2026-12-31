use cma_runtime_wire::home_request_equality::RetainedHomeRequest;
use cma_sandbox_domain::background_checkpoint_records::{
    same_background_checkpoint_plan, SandboxBackgroundCheckpointPlan,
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
fn retains_original_image_runtime_and_conversations() {
    let stored = json!({
        "snapshot": {
            "capture_id": "capture", "epoch": 7, "snapshot_class": "class",
            "home": {
                "request": {
                    "volume_id": "home", "sandbox_id": "sandbox",
                    "policy": {"storage_class": "storage", "capacity_gib": 30,
                        "template_name": "template", "template_generation": "one"},
                },
                "receipt": {"volume_id": "home", "request_sha256": "request", "storage_reference": "stored", "storage_generation": "two"},
            },
        },
        "runtime": {"boot_id": "boot", "runtime_id": "runtime", "runtime_version": "image", "provision_generation": 3, "bound_at": "exact-time"},
        "conversations": [
            {"agent_id": "first", "conversation_id": "conversation-a"},
            {"agent_id": "second", "conversation_id": "conversation-b"},
        ],
        "image": "original-image",
    });
    let prior: SandboxBackgroundCheckpointPlan<FixtureRequest> =
        serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(serde_json::to_value(&prior).unwrap(), stored);
    assert!(same_background_checkpoint_plan(&prior, &prior.clone()));
    for (pointer, value) in [
        ("/image", json!("other")),
        ("/snapshot/epoch", json!(8)),
        ("/snapshot/home/receipt/storage_generation", json!("other")),
        ("/runtime/bound_at", json!("another-time")),
        ("/runtime/boot_id", json!(null)),
        ("/conversations/0/agent_id", json!("other")),
        ("/conversations/0/conversation_id", json!("other")),
        (
            "/conversations",
            json!([
                {"agent_id": "second", "conversation_id": "conversation-b"},
                {"agent_id": "first", "conversation_id": "conversation-a"},
            ]),
        ),
    ] {
        let mut changed = stored.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        let current = serde_json::from_value(changed).unwrap();
        assert_ne!(prior, current, "{pointer}");
        assert!(
            !same_background_checkpoint_plan(&prior, &current),
            "{pointer}"
        );
    }
}
