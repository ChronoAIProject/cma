use super::binding_custody::{authority_records, authority_rows, rows_naming, unrelated_row};
use super::*;
use crate::store::agent_lifecycle_operations::LifecycleBehavior;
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

pub(super) fn task_input(
    request: serde_json::Value,
    behavior: LifecycleBehavior,
) -> LifecycleInput {
    LifecycleInput {
        request: serde_json::from_value(request).unwrap(),
        behavior,
        setup_message: None,
        resolved_image: None,
        capacity: None,
        managed_agent_instructions: None,
        capabilities: vec![Capability::UseOwnSandboxes],
        sandbox_availability: Default::default(),
        actor: None,
    }
}

pub(super) fn worktree_of(child: &Agent, status: WorktreeStatus) -> Worktree {
    Worktree {
        id: child.worktree_id.clone(),
        workspace_id: child.workspace_id.clone(),
        sandbox_id: child.sandbox_id.clone(),
        owner: child.owner.clone(),
        agent_id: Some(child.id.clone()),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: String::new(),
        status,
        revision: 1,
    }
}

/// Store the parent with the admission record of its creation.
pub(super) async fn insert_admitted(store: &MongoSandboxStore, parent: &Sandbox, id: &str) {
    let mut fresh =
        crate::store::sandbox_admission_mongo_integration_tests::sandbox(parent.id.as_str(), id);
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
        parent,
        0,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .unwrap();
    store.sandboxes.insert_one(row).await.unwrap();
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
    let input = task_input(
        serde_json::json!({"name": "initial-task", "initial_message": "first message"}),
        Default::default(),
    );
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
    let tree = worktree_of(&child, WorktreeStatus::Removed);
    insert_admitted(&store, &parent, &id).await;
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
    let active_parent = store
        .sandboxes
        .find_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap();
    agents
        .update_one(
            key.clone(),
            doc! {"$set": {"record.origin.operation_id": "foreign-initial-operation"}},
        )
        .await
        .unwrap();
    let foreign_origin = agents.find_one(key.clone()).await.unwrap();
    assert!(!store
        .retire_failed_bootstrap(&parent.owner, &lease, error)
        .await
        .unwrap());
    assert_eq!(agents.find_one(key.clone()).await.unwrap(), foreign_origin);
    assert_eq!(
        store
            .sandboxes
            .find_one(doc! {"_id": parent.id.as_str()})
            .await
            .unwrap(),
        active_parent
    );
    agents
        .update_one(
            key.clone(),
            doc! {"$set": {"record.origin.operation_id": &id}},
        )
        .await
        .unwrap();
    agents
        .update_one(
            key.clone(),
            doc! {"$set": {"record.conversation.first_message.failure.code": "runtime_lost"}},
        )
        .await
        .unwrap();
    let changed_message = agents.find_one(key.clone()).await.unwrap().unwrap();
    let decoded = crate::store::agents::read_agent(&changed_message).unwrap();
    assert!(decoded
        .conversation
        .first_message
        .as_ref()
        .unwrap()
        .validate()
        .is_ok());
    assert!(!store
        .retire_failed_bootstrap(&parent.owner, &lease, error)
        .await
        .unwrap());
    assert_eq!(
        agents.find_one(key.clone()).await.unwrap(),
        Some(changed_message)
    );
    assert_eq!(
        store
            .sandboxes
            .find_one(doc! {"_id": parent.id.as_str()})
            .await
            .unwrap(),
        active_parent
    );
    agents.update_one(key.clone(), doc! {"$set": {"record.conversation.first_message.failure.code": "agent_startup_failed"}}).await.unwrap();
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
    // Any binding of this Sandbox keeps it, however the row names it.
    let bindings = db.collection::<Document>("provider_bindings");
    let parent_key = doc! {"_id": parent.id.as_str()};
    for row in rows_naming(&parent.id) {
        bindings.insert_one(row.clone()).await.unwrap();
        let sandbox = store.sandboxes.find_one(parent_key.clone()).await.unwrap();
        let failed = agents.find_one(key.clone()).await.unwrap();
        assert!(
            !store
                .retire_failed_bootstrap(&parent.owner, &lease, error)
                .await
                .unwrap(),
            "{row}"
        );
        assert_eq!(
            store.sandboxes.find_one(parent_key.clone()).await.unwrap(),
            sandbox
        );
        assert_eq!(agents.find_one(key.clone()).await.unwrap(), failed);
        let same = doc! {"_id": row.get("_id")};
        assert_eq!(bindings.find_one(same.clone()).await.unwrap(), Some(row));
        bindings.delete_one(same).await.unwrap();
    }
    // Each other authority collection independently vetoes this same bootstrap.
    for (authority, row) in authority_rows(&parent.id) {
        let records = authority_records(&store, &db, authority);
        records.insert_one(row.clone()).await.unwrap();
        let before_parent = store.sandboxes.find_one(parent_key.clone()).await.unwrap();
        let before_agent = agents.find_one(key.clone()).await.unwrap();
        assert!(
            !store
                .retire_failed_bootstrap(&parent.owner, &lease, error)
                .await
                .unwrap(),
            "{authority:?}: {row}"
        );
        assert_eq!(
            store.sandboxes.find_one(parent_key.clone()).await.unwrap(),
            before_parent
        );
        assert_eq!(agents.find_one(key.clone()).await.unwrap(), before_agent);
        let same = doc! {"_id": row.get("_id")};
        assert_eq!(records.find_one(same.clone()).await.unwrap(), Some(row));
        records.delete_one(same).await.unwrap();
    }
    // The binding of another Sandbox does not.
    let unrelated = unrelated_row();
    bindings.insert_one(unrelated.clone()).await.unwrap();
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
    assert_eq!(
        bindings.find_one(doc! {}).await.unwrap(),
        Some(unrelated),
        "the other binding stays as it was"
    );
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
