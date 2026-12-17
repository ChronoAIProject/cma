use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Document};

use super::{event_id, historical::read_historical_event, read_event, DOCUMENT_SCHEMA_VERSION};

fn stored_event(kind: Document) -> Document {
    let sandbox_id = SandboxId("sbx_stored_history".into());
    doc! {
        "_id": event_id(&sandbox_id, 12),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "sandbox_id": sandbox_id.as_str(),
        "seq": 12_i64,
        "record": {
            "sandbox_id": sandbox_id.as_str(),
            "seq": 12_i64,
            "appended_at": "2026-09-05T00:00:00Z",
            "kind": kind,
        }
    }
}

#[test]
fn sandbox_history_preserves_payloads_and_raw_sequence() {
    for kind in [
        doc! {
            "type": "work_step_completed",
            "step": { "kind": "create_profile_workspace", "index": 2_i32 },
        },
        doc! {
            "type": "work_step_failed",
            "step": { "kind": "teardown_runtime" },
            "failure": { "class": "runtime_unavailable", "detail": "runtime did not stop" },
        },
        doc! { "type": "checkpoint_sealed", "object_reference": "stored-checkpoint" },
        doc! { "type": "status_changed", "from": "installing", "to": "active" },
        doc! { "type": "status_changed", "from": "credential_rotating", "to": "active" },
    ] {
        let document = stored_event(kind.clone());
        let history = read_historical_event(&document).unwrap().unwrap();
        let expected: serde_json::Value = mongodb::bson::deserialize_from_document(kind).unwrap();
        assert_eq!(history.seq, 12);
        assert_eq!(history.sandbox_id.as_str(), "sbx_stored_history");
        assert_eq!(history.appended_at, "2026-09-05T00:00:00Z");
        assert!(!history.kind.is_public_replay_event());
        assert_eq!(serde_json::to_value(history.kind).unwrap(), expected);
        assert_eq!(
            serde_json::to_value(read_event(&document).unwrap().kind).unwrap(),
            expected
        );
    }
}

#[test]
fn sandbox_history_rejects_malformed_payloads_and_excludes_current_events() {
    for kind in [
        doc! { "type": "work_step_completed", "step": { "kind": "unknown" } },
        doc! { "type": "work_step_completed", "step": { "kind": "create_profile_workspace" } },
        doc! { "type": "work_step_failed", "step": { "kind": "teardown_runtime" } },
        doc! { "type": "checkpoint_sealed", "object_reference": "checkpoint", "extra": true },
        doc! { "type": "status_changed", "from": "installing", "to": "unknown" },
    ] {
        assert!(read_historical_event(&stored_event(kind)).is_err());
    }
    let mut document =
        stored_event(doc! { "type": "status_changed", "from": "provisioning", "to": "active" });
    assert!(read_historical_event(&document).unwrap().is_none());
    assert!(read_event(&document).unwrap().kind.is_public_replay_event());
    document.insert("seq", 13_i64);
    assert!(matches!(
        read_event(&document),
        Err(SandboxStoreError::Corrupt(_))
    ));
}
