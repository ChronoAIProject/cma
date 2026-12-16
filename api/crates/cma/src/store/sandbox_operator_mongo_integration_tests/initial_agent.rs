use super::*;
use crate::store::{CreateResult, LifecycleInput, MongoAgentLifecycleStore};
use layer2_core::{
    profiles::WorkspaceProfileRef,
    sandbox::{
        store::{AgentLogStore, SandboxAdmission, SandboxAdmissionName, WorktreeStore},
        AgentLogKind, FirstMessageRecord, Worktree, WorktreeStatus,
    },
    Capability,
};
use mongodb::bson::{doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_initial_agent_retires_only_its_exclusive_undispatched_home() {
    check_initial_retirement(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_initial_agent_keeps_the_original_error_when_log_validation_aborts() {
    check_initial_retirement(true).await;
}

async fn check_initial_retirement(missing_log: bool) {
    let (db, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = store
        .enable_agent_ownership("bootstrap-worker".into())
        .await
        .unwrap();
    let ops = MongoAgentLifecycleStore::open(&db).await.unwrap();
    let mut parent = active_retirement_fixture();
    let mut project = workspace(&parent);
    project.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        project.profile.id.clone(),
        project.profile.revision,
    )];
    parent.profile.digest = layer2_core::profiles::content_digest(&parent.profile.content).unwrap();
    let input = LifecycleInput {
        request: serde_json::from_value(serde_json::json!({
            "name": "initial-task", "initial_message": "first message"
        }))
        .unwrap(),
        behavior: Default::default(),
        setup_message: None,
        resolved_image: None,
        capacity: None,
        managed_agent_instructions: None,
        capabilities: vec![Capability::UseOwnSandboxes],
        sandbox_availability: Default::default(),
        actor: None,
    };
    let CreateResult::Created(id) = ops.create(&parent.owner, "initial", input).await.unwrap()
    else {
        panic!("expected new lifecycle");
    };
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: id.clone(),
    };
    let mut child = agent(&parent, "agt_initial", AgentStatus::Failed);
    child.origin = AgentOrigin::Lifecycle {
        operation_id: id.clone(),
    };
    child.failure.as_mut().unwrap().class = "agent_startup_refused".into();
    child.conversation.conversation_id = None;
    child.conversation.runtime_generation = None;
    let mut first = FirstMessageRecord::new(&id, "first message", NOW).unwrap();
    first.fail_startup(NOW.into()).unwrap();
    child.conversation.first_message = Some(first);
    let tree = Worktree {
        id: child.worktree_id.clone(),
        workspace_id: project.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        agent_id: Some(child.id.clone()),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: String::new(),
        status: WorktreeStatus::Removed,
        revision: 1,
    };
    let mut fresh =
        crate::store::sandbox_admission_mongo_integration_tests::sandbox(parent.id.as_str(), &id);
    fresh.owner = parent.owner.clone();
    fresh.origin = parent.origin.clone();
    fresh.name = parent.name.clone();
    fresh.profile = parent.profile.clone();
    fresh.limits = parent.limits;
    fresh.credential = parent.credential.clone();
    let admission = SandboxAdmission::new(
        fresh,
        SandboxAdmissionName::Exact(parent.name.clone()),
        1,
        NOW.into(),
    )
    .unwrap();
    let row = crate::store::sandboxes::admitted_sandbox_document(
        &parent,
        0,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .unwrap();
    store.sandboxes.insert_one(row).await.unwrap();
    store.create_workspace(project.clone()).await.unwrap();
    store.create_worktree(tree).await.unwrap();
    store.create_agent(child.clone()).await.unwrap();
    let lease = ops.claim(&id).await.unwrap().unwrap().lease().unwrap();
    ops.mark_sandbox(&lease, parent.id.as_str()).await.unwrap();
    ops.mark_agent(&lease, child.id.as_str()).await.unwrap();
    let key = doc! {"_id":child.id.as_str()};
    let agents = db.collection::<Document>("agents");
    let debts = db.collection::<Document>("outbox_debts");
    let cleanup = doc! {"sandbox_id":parent.id.as_str(),"kind":"home_storage_release"};
    let error = "initial startup failed";
    assert!(!store
        .retire_failed_bootstrap(&parent.owner, &lease, error)
        .await
        .unwrap());
    let kind = AgentLogKind::StatusChanged {
        from: AgentStatus::Starting,
        to: AgentStatus::Failed,
    };
    let log = if missing_log {
        // The log validator aborts and quarantines a head with no backing entry.
        agents
            .update_one(
                key.clone(),
                doc! {"$set":{"last_seq":1_i64,"record.conversation.last_seq":1_i64}},
            )
            .await
            .unwrap();
        layer2_core::sandbox::AgentLogEntry {
            agent_id: child.id.clone(),
            seq: 1,
            appended_at: NOW.into(),
            kind,
        }
    } else {
        store
            .append_agent_log(&child.id, NOW.into(), kind)
            .await
            .unwrap()
    };
    agents.update_one(key.clone(), doc! {"$set":{
        "startup_failure_receipt.agent_log":mongodb::bson::serialize_to_document(&log).unwrap(),
        "startup_failure_receipt.purge_proof":{"kind":"agent_slot","slot":child.id.as_str(),"surviving_processes":0_i64},
        "startup_failure_receipt.sandbox_event":{"sandbox_id":parent.id.as_str()},
    }}).await.unwrap();
    assert!(!store
        .retire_failed_bootstrap(&SubjectId::new("other"), &lease, error)
        .await
        .unwrap());
    let mut sibling = agent(&parent, "agt_sibling", AgentStatus::Ready);
    sibling.workspace_id = project.id.clone();
    store.create_agent(sibling.clone()).await.unwrap();
    assert!(!store
        .retire_failed_bootstrap(&parent.owner, &lease, error)
        .await
        .unwrap());
    agents
        .delete_one(doc! {"_id":sibling.id.as_str()})
        .await
        .unwrap();
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap().status,
        SandboxStatus::Active
    );
    assert_eq!(debts.count_documents(cleanup.clone()).await.unwrap(), 0);
    assert_eq!(
        ops.read_for_owner(&parent.owner, &id)
            .await
            .unwrap()
            .unwrap()
            .status,
        "running"
    );
    let retired = store
        .retire_failed_bootstrap(&parent.owner, &lease, error)
        .await;
    let parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let operation = ops
        .read_for_owner(&parent.owner, &id)
        .await
        .unwrap()
        .unwrap();
    if missing_log {
        assert!(retired
            .unwrap_err()
            .to_string()
            .contains("SequenceConflict"));
        assert_eq!(parent.status, SandboxStatus::Active);
        assert!(!parent.lifecycle.owner_slot_released);
        assert_eq!(operation.status, "running");
        assert_eq!(debts.count_documents(cleanup).await.unwrap(), 0);
        db.drop().await.unwrap();
        return;
    }
    assert!(retired.unwrap());
    assert_eq!(parent.status, SandboxStatus::Retiring);
    assert!(parent.lifecycle.owner_slot_released);
    assert_eq!(
        store.get_agent(&child.id).await.unwrap().unwrap().status,
        AgentStatus::Deleted
    );
    assert_eq!(operation.status, "failed");
    assert!(operation.error.unwrap().contains("agent_startup_refused"));
    assert!(store
        .retire_failed_bootstrap(&parent.owner, &lease, error)
        .await
        .is_err());
    assert_eq!(debts.count_documents(cleanup).await.unwrap(), 1);
    db.drop().await.unwrap();
}
