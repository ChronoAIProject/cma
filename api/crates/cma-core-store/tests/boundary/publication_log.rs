use cma_core_store::{
    agent_log_segments::TransactionLogError,
    agent_worker_transaction::publication_log::{append_error, final_agent_and_logs},
};
use layer2_core::sandbox::{
    store::{AgentWorkMutation, SandboxStoreError},
    Agent, AgentLogKind, AgentStatus,
};
use mongodb::{
    bson::{deserialize_from_document, doc},
    error::{Error, ErrorKind},
};

const AT: &str = "2026-09-05T00:31:00Z";

fn batch(current: &Agent, next: Agent) -> AgentWorkMutation {
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: "worker".into(),
        fence: 1,
        agent: next,
        worktree: None,
        appended_at: AT.into(),
        sandbox_event: None,
        agent_logs: vec![
            AgentLogKind::Stopped {
                reason: "owner".into(),
            },
            AgentLogKind::Deleted,
        ],
    }
}

#[test]
fn the_batch_follows_the_current_head() {
    let mut current = super::retained_decisions::agent();
    current.status = AgentStatus::Stopping;
    current.ready_at = None;
    current.conversation.conversation_id = Some("conversation".into());
    current.conversation.last_seq = 40;
    let mut next = current.clone();
    next.conversation.last_seq = 42;
    let mutation = batch(&current, next.clone());
    let (published, logs) = final_agent_and_logs(&current, &mutation).unwrap();
    assert_eq!(published, next);
    let observed: Vec<_> = logs
        .iter()
        .map(|entry| {
            (
                entry.agent_id.clone(),
                entry.seq,
                entry.appended_at.as_str(),
            )
        })
        .collect();
    let id = current.id.clone();
    assert_eq!(observed, [(id.clone(), 41, AT), (id, 42, AT)]);
    assert!(matches!(logs[0].kind, AgentLogKind::Stopped { .. }));
    assert!(matches!(logs[1].kind, AgentLogKind::Deleted));

    // A conversation without its runtime generation is refused before any entry is numbered.
    next.conversation.runtime_generation = None;
    assert!(matches!(
        final_agent_and_logs(&current, &batch(&current, next)),
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    ));
}

#[test]
fn an_occupied_sequence_is_a_sequence_conflict() {
    let command = |code: i32| {
        let failure = deserialize_from_document(doc! {
            "code": code, "codeName": "Synthetic", "errmsg": "synthetic failure",
        })
        .unwrap();
        append_error(Error::from(ErrorKind::Command(failure)))
    };
    assert!(matches!(
        command(11000),
        TransactionLogError::Domain(SandboxStoreError::SequenceConflict)
    ));
    assert!(matches!(command(112), TransactionLogError::Driver(_)));
}
