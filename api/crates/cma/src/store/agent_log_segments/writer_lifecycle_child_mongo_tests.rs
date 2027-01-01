//! Publish a segmented child and its exact receipt with a retained Pause.
use super::*;
use crate::store::agent_log_segments::{
    publication::{self, PublicationIdentity},
    writer_reconcile,
};
use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
use layer2_core::sandbox::{
    lifecycle::MajorOpKind, store::*, AgentLogKind, AgentStatus, Sandbox, SandboxEvent,
    SandboxEventKind, SandboxStatus,
};

struct PauseWitness {
    parent: Sandbox,
    agent: Agent,
    event: SandboxEvent,
    log: AgentLogEntry,
    operation: PublicationIdentity,
    result: Binary,
}

async fn stage(f: &Fixture, parent: &Sandbox, session: &mut ClientSession) -> PauseWitness {
    let scope = TransactionScope::start(session).await.unwrap();
    let (session, pausing, lease) = f
        .store
        .stage_retained_pause_with_agents(
            scope,
            parent,
            RetainedPause {
                operation_id: "segmented-child-pause",
                owner_member: "fixture-manager",
                owner_epoch: 1,
                at: NOW,
                cause: RetainedPauseCause::Manual,
                notice: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(pausing.operation_lease(), Some(&lease));
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert_eq!(pausing.runtime, parent.runtime);
    assert_eq!(pausing.lifecycle.home, parent.lifecycle.home);
    let row = f
        .store
        .agents
        .find_one(doc! {"_id": f.agent.id.as_str()})
        .session(session)
        .await
        .unwrap()
        .unwrap();
    let agent = crate::store::agents::read_agent(&row).unwrap();
    assert_eq!(agent.status, AgentStatus::Paused);
    assert_eq!(
        agent.conversation.last_seq,
        f.agent.conversation.last_seq + 1
    );
    let log = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: NOW.into(),
        kind: AgentLogKind::StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Paused,
        },
    };
    let operation = PublicationIdentity {
        key: lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("pause.park_agent")
            .to_string(),
        fingerprint: publication::request_digest(&(&f.agent, &agent, [&log])).unwrap(),
        appended_at: NOW.into(),
    };
    let result = publication::result_digest(&agent).unwrap();
    PauseWitness {
        parent: pausing,
        agent,
        event: SandboxEvent {
            sandbox_id: parent.id.clone(),
            seq: 1,
            appended_at: NOW.into(),
            kind: SandboxEventKind::StatusChanged {
                from: SandboxStatus::Active,
                to: SandboxStatus::Pausing,
            },
        },
        log,
        operation,
        result,
    }
}

async fn observe_child(
    f: &Fixture,
    witness: &PauseWitness,
    result: &Binary,
    at: Option<mongodb::bson::Timestamp>,
) -> Result<writer_reconcile::Outcome, SandboxStoreError> {
    let mut start = f.client.start_session().snapshot(true);
    if let Some(at) = at {
        start = start.snapshot_time(at);
    }
    let mut snapshot = start.await.unwrap();
    writer_reconcile::reconcile(
        f.store.logs(),
        &witness.operation,
        &witness.agent,
        std::slice::from_ref(&witness.log),
        result,
        &mut snapshot,
    )
    .await
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn lifecycle_child_success_uncertainty_abort_and_foreign_receipt_are_exact() {
    let mut f = fixture(2).await;
    let parent = lifecycle_caller::native_pause_parent(&f).await;
    let mut session = transaction(&f).await;
    let aborted = stage(&f, &parent, &mut session).await;
    session.abort_transaction().await.unwrap();
    unchanged(&f).await;
    assert_eq!(
        f.store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert!(f
        .store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    assert!(matches!(
        observe_child(&f, &aborted, &aborted.result, None)
            .await
            .unwrap(),
        writer_reconcile::Outcome::Unknown
    ));

    let (admin, app) = keyed_restart::isolated(&mut f).await;
    let mut session = transaction(&f).await;
    let witness = stage(&f, &parent, &mut session).await;
    admin.database("admin").run_command(doc! {
        "configureFailPoint":"failCommand","mode":{"times":5_i32},
        "data":{"failCommands":["commitTransaction"],"appName":app,
        "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"injected uncertainty"}}
    }).await.unwrap();
    let committed = commit_transaction(&mut session).await;
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    assert!(matches!(
        committed,
        CommitOutcome::Committed | CommitOutcome::Unknown(_)
    ));
    assert_eq!(witness.operation.key, aborted.operation.key);
    // The injected answers end every commit attempt before its majority is awaited.
    let committed_at = session.operation_time();
    assert!(matches!(
        observe_child(&f, &witness, &witness.result, committed_at)
            .await
            .unwrap(),
        writer_reconcile::Outcome::Recorded(_)
    ));
    let mut foreign_result = witness.result.clone();
    foreign_result.bytes[0] ^= 1;
    assert!(observe_child(&f, &witness, &foreign_result, committed_at)
        .await
        .is_err());
    assert_eq!(
        f.store.get_sandbox(&parent.id).await.unwrap(),
        Some(witness.parent)
    );
    assert_eq!(
        f.store.get_agent(&f.agent.id).await.unwrap(),
        Some(witness.agent)
    );
    assert_eq!(f.store.agent_log.count_documents(doc! {}).await.unwrap(), 3);
    assert_eq!(
        collection(&f.store, PUBLICATIONS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        f.store.sandbox_events(&parent.id, 0, 10).await.unwrap(),
        [witness.event]
    );
    f.destroy().await;
}
