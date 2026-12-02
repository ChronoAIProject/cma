use super::*;

mod markers;
mod trigger;

pub(super) async fn assert_foreign_workspace_settles_startup() {
    Box::pin(assert_settlement(false)).await;
    Box::pin(assert_settlement(true)).await;
    Box::pin(trigger::assert_trigger_settlement()).await;
    Box::pin(markers::assert_marked_parent_does_not_hide_healthy_startup()).await;
}

async fn assert_settlement(onboarding: bool) {
    use crate::store::agent_admission::mongo_integration_tests::{
        c3b_native_startup_fixture, c3b_onboarding_startup_fixture,
    };
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
    use layer2_core::sandbox::store::{
        AgentAdmissionStore, AgentWorkDiscovery, SandboxEventStore, StartupWorkFilter,
        WorktreeStore,
    };
    use layer2_core::sandbox::{AgentLogKind, AgentOrigin, FirstMessageDelivery, SandboxEventKind};

    // Poll fixture admission separately from the settlement assertions.
    let fixture = if onboarding {
        tokio::spawn(Box::pin(c3b_onboarding_startup_fixture(
            "foreign_workspace_onboarding",
        )))
    } else {
        tokio::spawn(Box::pin(c3b_native_startup_fixture("foreign_workspace")))
    };
    let (client, name, store, admission, command_id) = fixture.await.unwrap();
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let lease = agent.operation_lease().unwrap().clone();
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let original = store.get_command(&command_id).await.unwrap().unwrap();
    let budget_id = format!("command:{command_id}");
    assert!(!budget_settled(&store, &budget_id).await);

    let mut older = admission.clone();
    older.agent_id = layer2_core::AgentId::generate();
    older.worktree_id = layer2_core::WorktreeId::generate();
    older.origin = AgentOrigin::Manual;
    older.creation_key = "older-foreign-startup".into();
    older.first_message = None;
    store.admit_agent(older.clone()).await.unwrap();
    store.agents.update_one(doc! {"_id": older.agent_id.as_str()},
        doc! {"$set": {"work_ready_at": "2026-09-05T00:00:00Z", "record.work.ready_at": "2026-09-05T00:00:00Z"}},
    ).await.unwrap();
    set_tree_field(&store, &older.worktree_id, "status", "ready", true).await;

    store
        .workspaces
        .update_one(
            doc! {"_id": agent.workspace_id.as_str()},
            doc! {"$set": {"owner": "foreign-owner", "record.owner": "foreign-owner"},
            "$inc": {"revision": 1_i64, "record.revision": 1_i64}},
        )
        .await
        .unwrap();
    let workspace = store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let bucket = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &[bucket],
        placement_revision: 1,
    };
    let (pending_ready, pending_record) = store
        .agents
        .find_one(doc! {"_id": older.agent_id.as_str()})
        .await
        .unwrap()
        .map(|row| (row.get_str("work_ready_at").unwrap().to_owned(), row))
        .unwrap();
    assert!(pending_ready.as_str() < agent.work.ready_at.as_str());
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    let [candidate] = page.candidates.as_slice() else {
        panic!("expected exactly one startup candidate");
    };
    assert_eq!(candidate.id, agent.id);
    let wrong = WorkScope {
        placement_revision: 2,
        ..scope
    };
    assert!(store
        .claim_in(&wrong, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .is_none());
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap().as_ref(),
        Some(&agent)
    );
    // First exercise a Ready Worktree on the earlier candidate. Then use a
    // Creating Worktree with a real preparation receipt, which is also ineligible.
    set_tree_field(&store, &older.worktree_id, "status", "creating", true).await;
    let receipt = layer2_core::sandbox::AgentWorkReceipt {
        effect: layer2_core::sandbox::AgentEffect::AddWorktree,
        operation_id: "fixture-preparation-operation".into(),
        request_sha256: "a".repeat(64),
        completed_at: older.event_at.clone(),
    };
    store.agents.update_one(doc! {"_id": older.agent_id.as_str()},
        doc! {"$set": {"record.work.receipts": [mongodb::bson::serialize_to_bson(&receipt).unwrap()]}},
    ).await.unwrap();
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    assert_eq!(page.candidates.as_slice(), std::slice::from_ref(candidate));

    let matching = workspace.resolved_commit.as_ref().unwrap();
    for (base, revision, discoverable) in [
        ("conflicting-fixture-base", None, false),
        (matching.as_str(), Some(agent.revision), true),
        ("", Some(agent.revision + 1), true),
    ] {
        set_tree_field(&store, &tree.id, "base_commit", base, false).await;
        let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
        assert_eq!(!page.candidates.is_empty(), discoverable);
        assert!(store
            .claim_in(&scope, candidate, now, revision)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .is_none());
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(&agent)
        );
        assert_eq!(
            store.get_command(&command_id).await.unwrap().as_ref(),
            Some(&original)
        );
    }
    let publication_base = if onboarding {
        String::new()
    } else {
        tree.base_commit.clone()
    };
    set_tree_field(&store, &tree.id, "base_commit", &publication_base, false).await;
    let revision = onboarding.then_some(agent.revision);
    for _ in 0..2 {
        assert!(store
            .claim_in(&scope, candidate, now, revision)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .is_none());
    }
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let failed = reopened.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(
        failed.failure.as_ref().unwrap().class,
        "agent_lineage_invalid"
    );
    assert_eq!(failed.operation_fence(), lease.op_fence);
    assert!(failed.operation_lease().is_none());
    assert!(failed.work.receipts.is_empty());
    assert_eq!(
        failed.conversation.last_seq,
        agent.conversation.last_seq + if onboarding { 2 } else { 1 }
    );
    let mut expected_tree = tree;
    expected_tree.base_commit = publication_base;
    assert_eq!(
        reopened.get_worktree(&agent.worktree_id).await.unwrap(),
        Some(expected_tree)
    );
    assert_eq!(
        store.get_workspace(&agent.workspace_id).await.unwrap(),
        Some(workspace)
    );
    let command = reopened.get_command(&command_id).await.unwrap().unwrap();
    assert_eq!(command.status, AgentResponseStatus::Failed);
    assert_eq!(command.receipt, original.receipt);
    assert!(command.work.dispatch.is_none());
    assert_eq!(command.work.failure.as_ref().unwrap().at, failed.updated_at);
    assert_failure_fence(&reopened, &command_id, lease.op_fence).await;
    assert!(budget_settled(&reopened, &budget_id).await);
    let logs = reopened
        .agent_log(&agent.id, agent.conversation.last_seq, 4)
        .await
        .unwrap();
    assert!(
        matches!(&logs[0].kind, AgentLogKind::InitialPreparationFailed { failure, .. }
        if failure.class == "agent_lineage_invalid")
    );
    if onboarding {
        let first = failed.conversation.first_message.as_ref().unwrap();
        assert_eq!(first.state, FirstMessageDelivery::Failed);
        assert!(first.common_binding.as_ref().unwrap().is_onboarding());
        assert!(matches!(
            logs[1].kind,
            AgentLogKind::FirstMessageChanged {
                state: FirstMessageDelivery::Failed,
                recovery_generation: 0,
            }
        ));
    }
    let events = reopened
        .sandbox_events(&agent.sandbox_id, 0, 16)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(&event.kind,
        SandboxEventKind::AgentStatusChanged { agent_id, from: AgentStatus::Starting,
            to: AgentStatus::Failed } if *agent_id == agent.id))
            .count(),
        1
    );
    let earlier_after = reopened
        .agents
        .find_one(doc! {"_id": older.agent_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        earlier_after.get("op_lease"),
        pending_record.get("op_lease")
    );
    assert_eq!(earlier_after.get_str("status").unwrap(), "starting");
    assert!(store
        .due_in(&scope, now, None, 1, filter)
        .await
        .unwrap()
        .candidates
        .is_empty());
    client.database(&name).drop().await.unwrap();
}

async fn set_tree_field(
    store: &MongoSandboxStore,
    tree: &layer2_core::WorktreeId,
    field: &str,
    value: &str,
    mirrored: bool,
) {
    let mut fields = doc! {format!("record.{field}"): value};
    if mirrored {
        fields.insert(field, value);
    }
    store
        .worktrees
        .update_one(doc! {"_id": tree.as_str()}, doc! {"$set": fields})
        .await
        .unwrap();
}

async fn budget_settled(store: &MongoSandboxStore, id: &str) -> bool {
    store
        .model_budget
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .expect("budget-enabled admission must reserve funding")
        .get_document("record")
        .unwrap()
        .get_document("reservation")
        .unwrap()
        .get_bool("settled")
        .unwrap()
}

async fn assert_failure_fence(
    store: &MongoSandboxStore,
    command_id: &layer2_core::ids::AgentCommandId,
    fence: u64,
) {
    let raw = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        raw.get_i64("startup_failure_fence").unwrap(),
        i64::try_from(fence).unwrap()
    );
}
