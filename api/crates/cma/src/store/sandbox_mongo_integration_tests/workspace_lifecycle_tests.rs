use super::*;
use crate::store::sandbox_mongo_integration_tests::work_lease_deadline;

mod authority_tests;
mod credential_purge_tests;
mod orphan_sweep_tests;
mod paused_removal_tests;
mod ready_publication_tests;
mod turn_timeout_purge_tests;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_admission_and_terminal_event_failures_roll_back_the_aggregate() {
    let (client, name) = database("workspace_rollback").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_workspace_rollback");
    store.create_sandbox(parent.clone()).await.unwrap();
    let conflicting = SandboxEvent {
        sandbox_id: parent.id.clone(),
        seq: 1,
        appended_at: NOW.into(),
        kind: SandboxEventKind::Created,
    };
    store
        .sandbox_events
        .insert_one(event_document(&conflicting).unwrap())
        .await
        .unwrap();

    let candidate = workspace(&parent, "wks_admission_rollback", "admission-rollback");
    assert_eq!(
        store
            .admit_workspace(workspace_admission(candidate.clone()))
            .await,
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(store.get_workspace(&candidate.id).await.unwrap(), None);
    let parent_row = store
        .sandboxes
        .find_one(doc! { "_id": parent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent_row.get_i64("last_seq").unwrap(), 0);
    assert!(!parent_row.contains_key("workspace_admission_fence"));

    let original = workspace(&parent, "wks_terminal_rollback", "terminal-rollback");
    store.create_workspace(original.clone()).await.unwrap();
    let failure = TypedFailure {
        class: "setup_failed".into(),
        detail: "command failed".into(),
    };
    let mut failed = original.clone();
    failed.work.schedule(WorkspaceWorkStep::None, NOW.into());
    failed
        .transition(WorkspaceStatus::Failed, NOW.into(), Some(failure.clone()))
        .unwrap();
    assert_eq!(
        store
            .commit(SandboxTransaction::SaveWorkspaceAndAppend {
                repository_runtime: None,
                expected_revision: original.revision,
                workspace: Box::new(failed),
                event_at: NOW.into(),
                event: SandboxEventKind::WorkspaceFailed {
                    workspace_id: original.id.clone(),
                    failure,
                },
            })
            .await,
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(
        store.get_workspace(&original.id).await.unwrap(),
        Some(original)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_claims_survive_reopen_and_fence_out_an_expired_worker() {
    let (client, name) = database("workspace_claims").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_workspace_claims");
    store.create_sandbox(parent.clone()).await.unwrap();
    let candidate = workspace(&parent, "wks_claims", "claims-project");
    store.create_workspace(candidate.clone()).await.unwrap();
    drop(store);

    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        store.due_workspace_work(NOW, 10).await.unwrap(),
        vec![candidate.id.clone()]
    );
    let first =
        store.claim_workspace_work(&candidate.id, "worker-a", NOW.into(), work_lease_deadline());
    let second =
        store.claim_workspace_work(&candidate.id, "worker-b", NOW.into(), work_lease_deadline());
    let (first, second) = tokio::join!(first, second);
    let claims = [first.unwrap(), second.unwrap()];
    assert_eq!(claims.iter().filter(|claim| claim.is_some()).count(), 1);
    let stale = claims.into_iter().flatten().next().unwrap();
    assert_eq!(stale.work.lease.as_ref().unwrap().fence, 1);

    // Expire both mirrors; a fabricated caller clock is no longer authority.
    store
        .workspaces
        .update_one(
            doc! {"_id":candidate.id.as_str()},
            doc! {"$set":{"work_lease_expires_at":NOW,"record.work.lease.expires_at":NOW}},
        )
        .await
        .unwrap();
    let takeover = store
        .claim_workspace_work(
            &candidate.id,
            "worker-c",
            "2026-09-05T00:01:00Z".into(),
            work_lease_deadline(),
        )
        .await
        .unwrap()
        .unwrap();
    let successor_lease = takeover.work.lease.as_ref().unwrap();
    assert_eq!(successor_lease.fence, 2);
    assert_eq!(successor_lease.holder, "worker-c");
    let stale_completion = ready_publication_tests::ready(&stale);
    assert_eq!(
        store.save_workspace(stale.revision, stale_completion).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_workspace(&candidate.id).await.unwrap(),
        Some(takeover)
    );
    assert!(store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_removal_locks_the_row_and_durably_admits_live_child_cleanup() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let (client, name) = database("workspace_removal").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("sbx_workspace_removal");
    store.create_sandbox(parent.clone()).await.unwrap();
    let candidate = workspace(&parent, "wks_atomic", "removal-project");
    assert_eq!(
        store
            .admit_workspace(workspace_admission(candidate.clone()))
            .await
            .unwrap(),
        WorkspaceAdmissionResult::Created(candidate.clone())
    );
    let query = doc! {"_id": candidate.id.as_str()};
    let row = store
        .workspaces
        .find_one(query.clone())
        .await
        .unwrap()
        .unwrap();
    let created: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(created.op_kind, MajorOpKind::CreateWorkspace);
    let (mut tree, mut agent) = worktree_and_agent(&parent.id);
    tree.path = format!("{}/.worktrees/{}", candidate.path, tree.name);
    store.create_worktree(tree.clone()).await.unwrap();
    agent.workspace_id = candidate.id.clone();
    store.create_agent(agent.clone()).await.unwrap();

    let removing = store
        .begin_workspace_removal(&candidate.id, &candidate.owner, MINUTE.into())
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    assert_eq!(removing.revision, 2);
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let raw = peer
        .workspaces
        .find_one(query.clone())
        .await
        .unwrap()
        .unwrap();
    let admitted: ActiveOpLease =
        mongodb::bson::deserialize_from_document(raw.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(admitted.op_kind, MajorOpKind::RemoveWorkspace);
    assert_eq!(admitted.op_fence, created.op_fence + 1);
    assert_ne!(admitted.op_id, created.op_id);
    assert_eq!(
        raw.get_document("workspace_removal_victims").unwrap(),
        &doc! {
            "agents": [agent.id.as_str()], "worktrees": [tree.id.as_str()],
        }
    );
    assert_eq!(raw.get_i64("removal_lock_fence").unwrap(), 1);
    assert_eq!(
        peer.begin_workspace_removal(&candidate.id, &candidate.owner, MINUTE.into())
            .await
            .unwrap(),
        removing
    );
    assert_eq!(peer.workspaces.find_one(query).await.unwrap(), Some(raw));
    assert_eq!(peer.get_agent(&agent.id).await.unwrap(), Some(agent));
    assert_eq!(peer.get_worktree(&tree.id).await.unwrap(), Some(tree));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn claims_are_exclusive_and_an_expired_lease_gets_a_higher_fence() {
    let (client, name) = database("claims").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let sandbox = provisioning_sandbox("sbx_claims");
    store.create_sandbox(sandbox.clone()).await.unwrap();

    let first =
        store.claim_sandbox_work(&sandbox.id, "worker-a", NOW.into(), work_lease_deadline());
    let second =
        store.claim_sandbox_work(&sandbox.id, "worker-b", NOW.into(), work_lease_deadline());
    let (first, second) = tokio::join!(first, second);
    let claims = [first.unwrap(), second.unwrap()];
    assert_eq!(claims.iter().filter(|claim| claim.is_some()).count(), 1);
    let claimed = claims.into_iter().flatten().next().unwrap();
    assert_eq!(claimed.work.lease.as_ref().unwrap().fence, 1);
    assert_eq!(claimed.revision, 2);

    // Expire both mirrors; a fabricated caller clock is no longer authority.
    store
        .sandboxes
        .update_one(
            doc! {"_id":sandbox.id.as_str()},
            doc! {"$set":{"work_lease_expires_at":NOW,"record.work.lease.expires_at":NOW}},
        )
        .await
        .unwrap();
    let takeover = store
        .claim_sandbox_work(
            &sandbox.id,
            "worker-c",
            "2026-09-05T00:01:00Z".into(),
            work_lease_deadline(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(takeover.work.lease.as_ref().unwrap().holder, "worker-c");
    assert_eq!(takeover.work.lease.as_ref().unwrap().fence, 2);
    assert_eq!(takeover.revision, 3);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn purge_transaction_removes_the_aggregate_hierarchy_events_and_checkpoints() {
    let (client, name) = database("purge").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let sandbox = retired_sandbox("sbx_purge");
    store.create_sandbox(sandbox.clone()).await.unwrap();
    let sandbox_id = sandbox.id.as_str();
    store
        .workspaces
        .insert_one(doc! { "_id": "wks_purge", "sandbox_id": sandbox_id })
        .await
        .unwrap();
    store
        .worktrees
        .insert_one(doc! { "_id": "wkt_purge", "sandbox_id": sandbox_id })
        .await
        .unwrap();
    store
        .agents
        .insert_one(doc! {
            "_id": "agt_purge",
            "sandbox_id": sandbox_id,
            "record": { "sandbox_id": sandbox_id, "conversation": {} },
        })
        .await
        .unwrap();
    store
        .agent_log
        .insert_one(doc! { "_id": "log_purge", "agent_id": "agt_purge" })
        .await
        .unwrap();
    store
        .sandbox_events
        .insert_one(doc! { "_id": "evt_purge", "sandbox_id": sandbox_id })
        .await
        .unwrap();
    store
        .checkpoints
        .insert_one(doc! { "_id": "chk_purge", "sandbox_id": sandbox_id })
        .await
        .unwrap();

    store
        .purge_sandbox(&sandbox.id, sandbox.revision, NOW)
        .await
        .unwrap();
    for collection in [
        &store.sandboxes,
        &store.workspaces,
        &store.worktrees,
        &store.agents,
        &store.agent_log,
        &store.sandbox_events,
        &store.checkpoints,
    ] {
        assert_eq!(
            collection.count_documents(Document::new()).await.unwrap(),
            0
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn orphan_workspace_recheck_uses_mongo_clock_when_manager_is_behind() {
    use self::orphan_sweep_tests::{assert_deferred, insert, mongo_time};
    use layer2_core::rfc3339_at;
    use std::time::Duration;

    let (admin, name) = database("orphan_clock_skew").await;
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let observed = writes.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command.get_str("update").ok() == Some(WORKSPACES) {
                observed.lock().unwrap().push(event.command);
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let missing = sandbox("sbx_orphan_clock_skew");
    let child = workspace(&missing, "wks_orphan_clock_skew", "orphan-skew");
    insert(&store, &child).await;
    let before = mongo_time(&store).await;
    let skewed_now = rfc3339_at(before - Duration::from_secs(45));
    assert_eq!(
        store
            .claim_workspace_work(&child.id, "slow-manager", skewed_now, work_lease_deadline())
            .await
            .unwrap(),
        None
    );
    let deferred = assert_deferred(&store, &child, before).await;
    assert!(!store
        .due_workspace_work(&rfc3339_at(mongo_time(&store).await), 50)
        .await
        .unwrap()
        .contains(&child.id));
    assert!(store
        .due_workspace_work(&deferred.work.ready_at, 50)
        .await
        .unwrap()
        .contains(&child.id));

    // Wire proof covers local wall-clock skew as well as the skewed sweep timestamp.
    {
        let writes = writes.lock().unwrap();
        assert_eq!(writes.len(), 1);
        let update = writes[0].get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        let fields = update.get_array("u").unwrap()[0]
            .as_document()
            .unwrap()
            .get_document("$set")
            .unwrap();
        let indexed_due = fields.get_document("work_ready_at").unwrap();
        assert_eq!(
            fields.get_document("record.work.ready_at").unwrap(),
            indexed_due
        );
        let expression = indexed_due
            .get_document("$dateToString")
            .unwrap()
            .get_document("date")
            .unwrap()
            .get_document("$dateAdd")
            .unwrap();
        assert_eq!(expression.get_str("startDate").unwrap(), "$$NOW");
        assert_eq!(expression.get_i64("amount").unwrap(), 30);
    }
    admin.database(&name).drop().await.unwrap();
}
