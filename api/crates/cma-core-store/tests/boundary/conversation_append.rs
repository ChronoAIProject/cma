use cma_core_store::{agent_log_segments::conversation::conversation_logs, conversation_append::*};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogKind};
use mongodb::bson::{doc, Bson};

use super::conversation_mutation_validation::append;

#[test]
fn appended_logs_follow_the_expected_sequence_without_a_gap() {
    let (_, mut mutation) = append();
    mutation.agent_logs.push(AgentLogKind::Deleted);
    let logs = conversation_logs(&mutation).unwrap();
    assert_eq!(logs.iter().map(|log| log.seq).collect::<Vec<_>>(), [3, 4]);
    for (log, kind) in logs.iter().zip(&mutation.agent_logs) {
        assert_eq!(&log.kind, kind);
        assert_eq!(log.agent_id, mutation.agent.id);
        assert_eq!(log.appended_at, mutation.appended_at);
    }
    mutation.expected_last_seq = u64::MAX - 1;
    assert_eq!(
        conversation_logs(&mutation),
        Err(SandboxStoreError::SequenceConflict)
    );
}

#[test]
fn an_append_replaces_only_the_agent_row_that_was_read() {
    let (current, mutation) = append();
    let expected = |lease: Bson| {
        doc! {
            "_id": "agt_fixture",
            "document_schema_version": 1_i64,
            "revision": 5_i64,
            "last_seq": 2_i64,
            "record.conversation.last_seq": 2_i64,
            "record.conversation.runtime_generation": 4_i64,
            "record.conversation.conversation_id": "conversation",
            "op_lease": lease,
            "status": "ready",
            "channel_history_seal": { "$exists": false },
        }
    };
    let filter = |row| append_filter(&current, &row, &mutation).unwrap();
    assert_eq!(filter(doc! {}), expected(doc! {"$exists": false}.into()));
    let lease = doc! {"op_id": "operation", "op_fence": 7_i64};
    assert_eq!(filter(doc! {"op_lease": &lease}), expected(lease.into()));
    assert_eq!(filter(doc! {"op_lease": null}), expected(Bson::Null));

    let refused = |revision, last_seq, generation| {
        let mut changed = mutation.clone();
        changed.expected_agent_revision = revision;
        changed.expected_last_seq = last_seq;
        changed.runtime_generation = generation;
        append_filter(&current, &doc! {}, &changed).unwrap_err()
    };
    assert_eq!(refused(u64::MAX, u64::MAX, 4), SandboxStoreError::Conflict);
    assert_eq!(
        refused(5, u64::MAX, u64::MAX),
        SandboxStoreError::Corrupt("agent log sequence exceeds the BSON integer range".into())
    );
    assert_eq!(
        refused(5, 2, u64::MAX),
        SandboxStoreError::Corrupt("Agent output generation exceeds the BSON integer range".into())
    );
}
