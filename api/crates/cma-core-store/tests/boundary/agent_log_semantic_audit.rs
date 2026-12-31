use std::sync::Mutex;

use cma_core_store::{
    agent_log_segments::TransactionLogError,
    agent_log_storage::{
        metadata::history_identity,
        semantic_audit::{audit_observed, SemanticAuditTerminal},
        LogIntegrity, INTEGRITY_FIELD,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::SandboxStoreError, AgentLogCheckpoint, AgentLogEntry, AgentLogKind,
};
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession,
};

struct Terminal {
    session: Document,
    row: Document,
    writes: Mutex<Vec<&'static str>>,
    refuse_write: bool,
}

impl SemanticAuditTerminal for Terminal {
    fn abort<'a>(&'a self, session: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        assert_eq!(session.id(), &self.session);
        self.writes.lock().unwrap().push("abort");
        Box::pin(async {})
    }

    fn quarantine<'a>(
        &'a self,
        row: &'a Document,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        assert_eq!(row, &self.row);
        self.writes.lock().unwrap().push("quarantine");
        Box::pin(async move {
            if self.refuse_write {
                return Err(SandboxStoreError::Corrupt("quarantine refused".into()).into());
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn semantic_audit_revokes_only_the_matching_checkpoint() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .unwrap();
    let agents = client.database("audit_recording").collection("agents");
    let mut session = client.start_session().await.unwrap();
    let mut agent = super::super::retained_decisions::agent();
    agent.conversation.runtime_generation = None;
    let mut terminal = Terminal {
        session: session.id().clone(),
        row: Document::new(),
        writes: Mutex::default(),
        refuse_write: false,
    };
    let empty = audit_observed(&agents, &terminal, &agent, &[], &mut session, None)
        .await
        .unwrap();
    assert!(empty.valid);
    assert_eq!(empty.through_seq, 0);
    assert!(terminal.writes.get_mut().unwrap().is_empty());

    agent.conversation.last_seq = 1;
    let valid = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 1,
        appended_at: "2026-09-05T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    };
    let checkpoint = AgentLogCheckpoint::empty()
        .after_append(std::slice::from_ref(&valid), &agent)
        .unwrap();
    assert!(checkpoint.valid);
    let mut integrity = LogIntegrity {
        head_seq: 1,
        entry_count: 1,
        encoded_bytes: 214,
        head_hash: [17; 32],
        bound_agent_revision: 5,
        history_identity: history_identity(&agent),
        semantic: checkpoint,
    };
    terminal.row = doc! { "_id": "agt_fixture", INTEGRITY_FIELD: integrity.to_document().unwrap() };
    let damaged = [AgentLogEntry {
        kind: AgentLogKind::ModeChanged {
            mode: "wrong creation".into(),
        },
        ..valid
    }];
    let refused = audit_observed(
        &agents,
        &terminal,
        &agent,
        &damaged,
        &mut session,
        Some(&terminal.row),
    )
    .await;
    assert!(matches!(
        refused,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "retained semantic history has no matching creation"
    ));
    assert_eq!(
        std::mem::take(terminal.writes.get_mut().unwrap()),
        ["abort", "quarantine"]
    );

    terminal.refuse_write = true;
    let refused = audit_observed(
        &agents,
        &terminal,
        &agent,
        &damaged,
        &mut session,
        Some(&terminal.row),
    )
    .await;
    assert!(matches!(
        refused,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "quarantine refused"
    ));
    assert_eq!(
        std::mem::take(terminal.writes.get_mut().unwrap()),
        ["abort", "quarantine"]
    );

    integrity.bound_agent_revision = 4;
    let old_position = doc! { INTEGRITY_FIELD: integrity.to_document().unwrap() };
    let untrusted = audit_observed(
        &agents,
        &terminal,
        &agent,
        &damaged,
        &mut session,
        Some(&old_position),
    )
    .await
    .unwrap();
    assert!(!untrusted.valid);
    assert_eq!(untrusted.through_seq, 1);
    assert!(terminal.writes.get_mut().unwrap().is_empty());

    integrity.bound_agent_revision = 5;
    integrity.history_identity[0] ^= 1;
    let foreign = doc! { INTEGRITY_FIELD: integrity.to_document().unwrap() };
    let untrusted = audit_observed(
        &agents,
        &terminal,
        &agent,
        &damaged,
        &mut session,
        Some(&foreign),
    )
    .await
    .unwrap();
    assert!(!untrusted.valid);
    assert_eq!(untrusted.through_seq, 1);
    assert!(terminal.writes.get_mut().unwrap().is_empty());

    // The exact position and lineage do not revive a checkpoint that was never
    // valid, that disagrees with this Agent or that the row does not carry.
    integrity.history_identity[0] ^= 1;
    let mut invalid = integrity.clone();
    invalid.semantic.valid = false;
    let mut disagreeing = integrity.clone();
    disagreeing.semantic.through_seq = 2;
    assert!(!disagreeing.semantic.matches_agent(&agent));
    for row in [
        doc! { INTEGRITY_FIELD: invalid.to_document().unwrap() },
        doc! { INTEGRITY_FIELD: disagreeing.to_document().unwrap() },
        doc! { "_id": "agt_fixture" },
    ] {
        let untrusted = audit_observed(
            &agents,
            &terminal,
            &agent,
            &damaged,
            &mut session,
            Some(&row),
        )
        .await
        .unwrap();
        assert!(!untrusted.valid);
        assert_eq!(untrusted.through_seq, 1);
        assert!(terminal.writes.get_mut().unwrap().is_empty());
    }
}
