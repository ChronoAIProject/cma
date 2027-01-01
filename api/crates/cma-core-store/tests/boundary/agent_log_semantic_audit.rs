use super::super::{
    agent_log_legacy_proof::{steps, LentStore},
    played_server::{refused, take},
};
use cma_core_store::{
    agent_log_segments::TransactionLogError,
    agent_log_storage::{
        metadata::history_identity, semantic_audit::audit_observed, LogIntegrity, INTEGRITY_FIELD,
    },
};
use layer2_core::sandbox::{
    store::SandboxStoreError, AgentLogCheckpoint, AgentLogEntry, AgentLogKind,
};
use mongodb::bson::doc;

/// The reads end before the row is quarantined.
const ENDED: [&str; 2] = ["abortTransaction in", "update agents out"];

#[tokio::test]
async fn semantic_audit_revokes_only_the_matching_checkpoint() {
    let (store, server) = LentStore::played(true).await;
    let mut session = store.transaction(&server).await;
    let mut agent = super::super::retained_decisions::agent();
    agent.conversation.runtime_generation = None;
    let empty = audit_observed(store.logs(), &agent, &[], &mut session, None)
        .await
        .unwrap();
    assert!(empty.valid);
    assert_eq!(empty.through_seq, 0);
    assert!(take(&server).is_empty());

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
    let row = doc! { "_id": "agt_fixture", "last": 1_i64, INTEGRITY_FIELD: integrity.to_document().unwrap() };
    let damaged = [AgentLogEntry {
        kind: AgentLogKind::ModeChanged {
            mode: "wrong creation".into(),
        },
        ..valid
    }];
    let revoked = audit_observed(store.logs(), &agent, &damaged, &mut session, Some(&row)).await;
    assert!(matches!(
        revoked,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "retained semantic history has no matching creation"
    ));
    assert_eq!(steps(&server), ENDED);

    // A refused quarantine and a changed row keep their own error, and neither is a verdict.
    let changed = doc! {"ok": 1, "n": 0_i32, "nModified": 0_i32};
    for (answer, unanswered) in [(refused(), true), (changed, false)] {
        session = store.transaction(&server).await;
        server.lock().unwrap().updates.push_back(answer);
        let unwritten =
            audit_observed(store.logs(), &agent, &damaged, &mut session, Some(&row)).await;
        assert!(match unwritten {
            Err(TransactionLogError::Driver(_)) => unanswered,
            Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(message))) => {
                !unanswered
                    && message == "Agent history changed before quarantine could be persisted"
            }
            _ => false,
        });
        assert_eq!(steps(&server), ENDED);
    }

    integrity.bound_agent_revision = 4;
    let old_position = doc! { INTEGRITY_FIELD: integrity.to_document().unwrap() };
    let untrusted = audit_observed(
        store.logs(),
        &agent,
        &damaged,
        &mut session,
        Some(&old_position),
    )
    .await
    .unwrap();
    assert!(!untrusted.valid);
    assert_eq!(untrusted.through_seq, 1);
    assert!(take(&server).is_empty());

    integrity.bound_agent_revision = 5;
    integrity.history_identity[0] ^= 1;
    let foreign = doc! { INTEGRITY_FIELD: integrity.to_document().unwrap() };
    let untrusted = audit_observed(store.logs(), &agent, &damaged, &mut session, Some(&foreign))
        .await
        .unwrap();
    assert!(!untrusted.valid);
    assert_eq!(untrusted.through_seq, 1);
    assert!(take(&server).is_empty());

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
        let untrusted = audit_observed(store.logs(), &agent, &damaged, &mut session, Some(&row))
            .await
            .unwrap();
        assert!(!untrusted.valid);
        assert_eq!(untrusted.through_seq, 1);
        assert!(take(&server).is_empty());
    }
}
