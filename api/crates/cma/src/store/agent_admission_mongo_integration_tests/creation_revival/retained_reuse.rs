use super::*;
use crate::store::agent_admission_records::reconcile_existing;
use crate::store::agent_log_segments::{admission::apply, transaction_scope::TransactionScope};
use layer2_core::sandbox::AgentStatus;
use mongodb::bson::Bson;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn paused_profile_reuse_reconciles_the_child_revive_lease() {
    assert_retained_reuse("missing_reuse_lease", None).await;
    assert_retained_reuse("null_reuse_lease", Some(Bson::Null)).await;
}

async fn assert_retained_reuse(suffix: &str, predecessor_lease: Option<Bson>) {
    let (client, database, store, sandbox, mut workspace, mut profile) = fixture(suffix).await;
    workspace.profile.content.agent_profiles = vec![layer2_core::profiles::AgentProfileRef::new(
        profile.profile.id.clone(),
        profile.profile.revision,
    )];
    workspace.profile.digest =
        layer2_core::profiles::content_digest(&workspace.profile.content).unwrap();
    let revision = workspace.revision;
    workspace.revision += 1;
    profile.origin = AgentOrigin::WorkspaceProfile { index: 0 };
    profile.creation_key = format!("workspace-profile:{}:0", workspace.id);
    store.save_workspace(revision, workspace).await.unwrap();
    let created = store.admit_agent(profile.clone()).await.unwrap();
    let mut child = created.creation().agent.clone();
    child.status = AgentStatus::Paused;
    child.conversation.conversation_id = Some("fixture-retained-conversation".into());
    child.conversation.runtime_generation = Some(1);
    child.ready_at = Some(NOW.into());
    child.work.settle(NOW.into());
    // Reuse audits the opened conversation against its historical log.
    let key = doc! {"_id": child.id.as_str()};
    store.agents.delete_one(key.clone()).await.unwrap();
    store
        .agent_log
        .delete_many(doc! {"agent_id": child.id.as_str()})
        .await
        .unwrap();
    child.hydrate_operation_lease(None);
    store.insert_retained_history_fixture(&mut child, NOW).await;
    if let Some(lease) = &predecessor_lease {
        store
            .agents
            .update_one(key.clone(), doc! {"$set": {"op_lease": lease.clone()}})
            .await
            .unwrap();
    }
    let row = store.agents.find_one(key).await.unwrap().unwrap();
    assert_eq!(row.get("op_lease"), predecessor_lease.as_ref());
    let before = store.get_agent(&child.id).await.unwrap().unwrap();
    assert_eq!(before.status, AgentStatus::Paused);
    assert!(before.operation_lease().is_none());
    assert_eq!(before.operation_fence(), 0);
    let paused = pause(
        &store,
        store.get_sandbox(&sandbox.id).await.unwrap().unwrap(),
    )
    .await;

    let mut trigger = profile;
    trigger.origin = AgentOrigin::Trigger {
        trigger_id: "fixture-retained-trigger".into(),
        launch_id: "fixture-retained-launch".into(),
    };
    trigger.creation_key = format!("trigger-profile:{suffix}");
    trigger.agent_id = AgentId::generate();
    trigger.worktree_id = WorktreeId::generate();
    trigger.event_at = CHILD_ADMITTED_AT.into();
    assert_ne!(paused.last_activity_at, trigger.event_at);

    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let result = Box::pin(apply(&store, &trigger, true, None, &mut scope)).await;
    let receipt = match result {
        Ok(AdmissionReceipt::Existing(creation)) => *creation,
        _ => panic!("fixture must reuse the retained Agent without writing history"),
    };
    scope.release().commit_transaction().await.unwrap();
    let committed_at = session.operation_time().unwrap();
    let after = store.get_agent(&child.id).await.unwrap().unwrap();
    assert_eq!(receipt.agent, after);
    let lease = after.operation_lease().unwrap();
    let reviving = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
    assert_retained_revive(&paused, &reviving);
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.op_id, reviving.in_flight_operation().unwrap().op_id);
    assert!(lease.op_fence > before.operation_fence());
    assert_eq!(reviving.last_activity_at, trigger.event_at);
    let event = only_revival_event(&store, &sandbox.id).await;
    assert_eq!(event.appended_at, trigger.event_at);

    let reopened = MongoSandboxStore::open(&client, &database).await.unwrap();
    reopened
        .install_sandbox_admission_routing_fixture()
        .unwrap();
    let reconciled = reconcile_existing(&reopened, &trigger, receipt.clone(), Some(committed_at))
        .await
        .unwrap();
    assert_eq!(reconciled.creation(), &receipt);
    let replay = reopened.admit_agent_reusing_profile(trigger).await.unwrap();
    assert_eq!(replay.creation(), &receipt);
    assert_eq!(
        reopened.get_sandbox(&sandbox.id).await.unwrap(),
        Some(reviving)
    );
    assert_eq!(only_revival_event(&reopened, &sandbox.id).await, event);
    assert_eq!(reopened.agents.count_documents(doc! {}).await.unwrap(), 1);
    client.database(&database).drop().await.unwrap();
}
