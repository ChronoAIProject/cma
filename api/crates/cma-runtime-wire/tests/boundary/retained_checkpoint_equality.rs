use cma_runtime_wire::checkpoint::{CheckpointReceipt, WriterState};
use cma_runtime_wire::home_snapshot::{HomeSnapshotObservation, HomeSnapshotReceipt};
use cma_runtime_wire::home_snapshot_equality::{same_snapshot_export, same_snapshot_observation};
use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotConversationIdentity, HomeSnapshotExportConversation, HomeSnapshotExportReceipt,
};

#[test]
fn snapshot_observation_retains_each_field() {
    let original = HomeSnapshotObservation {
        receipt: HomeSnapshotReceipt {
            capture_id: "capture".into(),
            request_sha256: "1".repeat(64),
            snapshot_reference: "reference".into(),
            snapshot_generation: "0001".into(),
        },
        captured_at: Some("2025-01-01T00:00:00.000Z".into()),
        ready: false,
    };
    assert!(same_snapshot_observation(&original, &original.clone()));
    let changed: [fn(&mut HomeSnapshotObservation); 7] = [
        |v| v.receipt.capture_id.push('2'),
        |v| v.receipt.request_sha256 = "2".repeat(64),
        |v| v.receipt.snapshot_reference.push('2'),
        |v| v.receipt.snapshot_generation = "1".into(),
        |v| v.captured_at = None,
        |v| v.captured_at = Some("2025-01-01T00:00:00Z".into()),
        |v| v.ready = true,
    ];
    for edit in changed {
        let mut other = original.clone();
        edit(&mut other);
        assert!(!same_snapshot_observation(&original, &other));
        assert!(!same_snapshot_observation(&other, &original));
    }
    let mut absent = original;
    absent.captured_at = None;
    assert!(same_snapshot_observation(&absent, &absent));
    let mut empty = absent.clone();
    empty.captured_at = Some(String::new());
    assert!(!same_snapshot_observation(&absent, &empty));
}

#[test]
fn export_receipt_retains_every_ordered_field() {
    let item = |agent: &str, conversation: &str| HomeSnapshotExportConversation {
        identity: HomeSnapshotConversationIdentity {
            agent_id: agent.into(),
            conversation_id: conversation.into(),
        },
        archive_sha256: "c".repeat(64),
    };
    let original = HomeSnapshotExportReceipt {
        request_sha256: "a".repeat(64),
        checkpoint: CheckpointReceipt {
            epoch: u64::MAX,
            object_reference: "immutable/object".into(),
            sha256: "b".repeat(64),
            writers: WriterState::Resumed,
        },
        archive_bytes: 4096,
        conversations: vec![item("agent", "a"), item("agent", "b")],
    };
    assert!(same_snapshot_export(&original, &original.clone()));
    let changed: [fn(&mut HomeSnapshotExportReceipt); 11] = [
        |v| v.request_sha256 = "b".repeat(64),
        |v| v.checkpoint.epoch -= 1,
        |v| v.checkpoint.object_reference.push('2'),
        |v| v.checkpoint.sha256 = "a".repeat(64),
        |v| v.checkpoint.writers = WriterState::Held,
        |v| v.archive_bytes += 1,
        |v| v.conversations.swap(0, 1),
        |v| v.conversations.truncate(1),
        |v| v.conversations[1].archive_sha256 = "d".repeat(64),
        |v| v.conversations[1].identity.agent_id.push('2'),
        |v| v.conversations[1].identity.conversation_id.push('2'),
    ];
    for edit in changed {
        let mut other = original.clone();
        edit(&mut other);
        assert!(!same_snapshot_export(&original, &other));
        assert!(!same_snapshot_export(&other, &original));
    }
    let mut held = original;
    held.conversations.clear();
    held.checkpoint.writers = WriterState::Held;
    assert!(same_snapshot_export(&held, &held.clone()));
}
