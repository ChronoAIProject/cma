use super::super::agents::paused_agent_successor;
use super::*;
use crate::store::agent_log_segments::read_format;
use crate::store::agents::read_agent;
use crate::store::sandbox_maintenance::mongo_integration_tests::{database, ready_agent};
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::active_pause_fixture;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentLogStore, SandboxEventStore, SandboxLifecycleCommandStore, SandboxStore,
};
use layer2_core::sandbox::{Agent, AgentLogKind, AgentStatus, AgentWorkState};

impl MongoSandboxStore {
    pub(crate) async fn seed_prepaid_pause_fixture(&self) -> (Sandbox, Vec<Agent>) {
        let (parent, mut agents) = active_pause_fixture(self, "prepaid_funding").await;
        let mut working = ready_agent(&parent, "agt_prepaid_funding_working");
        working.status = AgentStatus::Working;
        working.work = AgentWorkState::settled(parent.updated_at.clone());
        self.insert_retained_history_fixture(&mut working, &parent.updated_at)
            .await;
        agents.push(working);
        (parent, agents)
    }
}

#[test]
fn lifecycle_command_receipt_requires_an_exact_bson_string() {
    let receipt = LifecycleCommandReceipt {
        event: SandboxEvent {
            sandbox_id: layer2_core::SandboxId::generate(),
            seq: 1,
            appended_at: "2026-09-05T00:01:00Z".into(),
            kind: SandboxEventKind::StatusChanged {
                from: SandboxStatus::Active,
                to: SandboxStatus::Pausing,
            },
        },
        digest: "expected-digest".into(),
    };
    let row = sandbox_events::event_document(&receipt.event).unwrap();
    for (value, matches) in [
        (Some(Bson::from("expected-digest")), true),
        (
            Some(Bson::Array(vec![Bson::from("expected-digest")])),
            false,
        ),
        (None, false),
        (Some(Bson::from("different-digest")), false),
    ] {
        let mut candidate = row.clone();
        if let Some(value) = value {
            candidate.insert("lifecycle_command_receipt", value);
        }
        assert_eq!(
            sandbox_events::read_event(&candidate).unwrap(),
            receipt.event
        );
        assert_eq!(receipt.matches_digest(&candidate), matches);
    }
}

#[test]
fn paused_agent_successor_uses_only_valid_persisted_fences() {
    let pause = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let mut prior = ActiveOpLease::successor(
        None,
        "start".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        1_000,
    )
    .unwrap();
    prior.op_fence = 17;
    for (row, expected) in [
        (doc! {}, 1),
        (doc! { "op_lease": Bson::Null }, 1),
        (doc! { "op_lease": { "op_fence": 17_i32 } }, 18),
        (
            doc! { "op_lease": bson::serialize_to_document(&prior).unwrap() },
            18,
        ),
    ] {
        let next = paused_agent_successor(&row, &pause).unwrap();
        assert_eq!(next.op_fence, expected);
        assert_eq!(next.deadline_at_ms, pause.deadline_at_ms);
        assert_eq!(next.op_id, pause.op_id);
    }
    for envelope in [
        doc! { "op_fence": 0_i64 },
        doc! { "op_fence": -1_i64 },
        doc! { "op_fence": "17" },
        doc! { "op_fence": 17_i64, "op_id": "incomplete" },
        doc! { "op_fence": i64::MAX },
    ] {
        assert!(paused_agent_successor(&doc! { "op_lease": envelope }, &pause).is_err());
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_pause_command_parks_settled_ready_agents_in_both_log_formats() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (parent, mut children) = active_pause_fixture(&store, "pause_command").await;
    let mut legacy = ready_agent(&parent, "agt_pause_command_legacy");
    legacy.work = AgentWorkState::settled(parent.updated_at.clone());
    store
        .insert_retained_history_fixture(&mut legacy, &parent.updated_at)
        .await;
    children.push(legacy);

    for (index, agent) in children.iter().enumerate() {
        let row = store
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read_format(&row).unwrap().is_some(), index < 2);
        store
            .agents
            .update_one(
                doc! { "_id": agent.id.as_str() },
                doc! { "$set": { "op_lease": { "op_fence": 17_i64 } } },
            )
            .await
            .unwrap();
    }
    let command = SandboxLifecycleCommand::pause(
        parent.id.clone(),
        parent.owner.clone(),
        parent.updated_at.clone(),
        None,
    );
    let SandboxLifecycleCommandResult::Accepted(first) = store
        .schedule_sandbox_lifecycle(command.clone())
        .await
        .unwrap()
    else {
        panic!("owner Pause was refused");
    };
    assert_eq!(
        first.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(first.sandbox.status, SandboxStatus::Pausing);
    assert_eq!(first.sandbox.revision, parent.revision + 1);
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(first.sandbox.clone())
    );
    assert_eq!(
        store.schedule_sandbox_lifecycle(command).await.unwrap(),
        SandboxLifecycleCommandResult::Accepted(SandboxLifecycleCommandOutcome {
            sandbox: first.sandbox.clone(),
            disposition: SandboxLifecycleCommandDisposition::AlreadyScheduled,
        }),
    );
    let row = store
        .sandboxes
        .find_one(doc! { "_id": parent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("op_pause_cause").unwrap(), "manual");
    let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Pausing,
        }
    );
    for agent in children {
        let row = store
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        let child = read_agent(&row).unwrap();
        assert_eq!(child.status, AgentStatus::Paused);
        assert_eq!(child.revision, agent.revision + 1);
        let lease = child.operation_lease().unwrap();
        assert_eq!(lease.op_fence, 18);
        assert_eq!(lease.op_id, first.sandbox.operation_lease().unwrap().op_id);
        let tail = store
            .agent_log(&agent.id, agent.conversation.last_seq, 10)
            .await
            .unwrap();
        assert_eq!(tail.len(), 1);
        assert_eq!(
            tail[0].kind,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Ready,
                to: AgentStatus::Paused,
            }
        );
    }
    client.database(&name).drop().await.unwrap();
}
