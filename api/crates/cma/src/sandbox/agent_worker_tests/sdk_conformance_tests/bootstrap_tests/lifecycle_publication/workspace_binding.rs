use super::*;

async fn pending_initial_credential() -> (Fixture, Agent) {
    use layer2_core::sandbox::store::WorkAuthorityProtocol;

    let mut fixture = Fixture::new().await;
    let protocol = Some(WorkAuthorityProtocol::RenewedV1);
    fixture.bootstrap.ready_parent.work.authority_protocol = protocol;
    fixture.bootstrap.ready_workspace.work.authority_protocol = protocol;
    let waiting = fixture.bootstrap.admit(Some("queued prompt")).await;
    let h = &fixture.bootstrap.harness;
    let mut booted = fixture.bootstrap.ready_parent.clone();
    booted.status = SandboxStatus::Provisioning;
    booted.credential.pending = booted.credential.current.take();
    booted.credential.delivered = false;
    let sandbox_revision = h
        .store
        .get_sandbox(&waiting.sandbox_id)
        .await
        .unwrap()
        .unwrap()
        .revision;
    booted.revision = sandbox_revision + 1;
    h.store
        .save_sandbox(sandbox_revision, booted)
        .await
        .unwrap();

    let mut preparing = h
        .store
        .get_workspace(&waiting.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let expected = preparing.revision;
    preparing.work.authority_protocol = protocol;
    preparing.revision += 1;
    h.store.save_workspace(expected, preparing).await.unwrap();

    // Both live parents use the same envelope the renewable staging workers write.
    let database = fixture.admin.database(&fixture.database);
    for (collection, id) in [
        ("sandboxes", waiting.sandbox_id.as_str()),
        ("workspaces", waiting.workspace_id.as_str()),
    ] {
        let row = database
            .collection::<Document>(collection)
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_i64("document_schema_version").unwrap(), 3);
    }

    (fixture, waiting)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn workspace_wait_requeues_after_concurrent_initial_credential_delivery() {
    let (fixture, waiting) = pending_initial_credential().await;
    let h = &fixture.bootstrap.harness;
    let (claimed, now) = fixture.claim(&waiting.id).await;
    let requests_before = h.backend.requests().await.len();
    *fixture.trace.deliver_initial_credential.lock().unwrap() = Some(waiting.sandbox_id.clone());
    h.worker
        .execute_claimed_for_test(claimed.clone(), now)
        .await
        .unwrap();
    let parent = h
        .store
        .get_sandbox(&waiting.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert!(parent.credential.delivered);
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    assert!(parent.credential.current.is_some());
    assert!(parent.credential.pending.is_none());
    assert_eq!(
        h.store
            .get_workspace(&waiting.workspace_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Preparing
    );
    let deferred = h.stored(&waiting.id).await;
    assert_eq!(deferred.status, AgentStatus::Starting);
    assert_eq!(
        deferred.operation_lease().map(|lease| lease.op_kind),
        Some(MajorOpKind::StartAgent)
    );
    assert!(deferred.has_no_runtime_effects());
    assert!(deferred.work.lease.is_none());
    assert_eq!(
        deferred.conversation.first_message,
        waiting.conversation.first_message
    );
    assert_eq!(h.backend.requests().await.len(), requests_before);

    fixture.bootstrap.ready().await;
    let (next, now) = fixture.claim(&waiting.id).await;
    assert!(next.work.next_fence > claimed.work.next_fence);
    h.worker.execute_claimed_for_test(next, now).await.unwrap();
    let ready = h
        .store
        .get_workspace(&waiting.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_bound(&fixture, &claimed, &ready, requests_before).await;
    fixture.cleanup().await;
}

#[path = "workspace_wait_expiry.rs"]
mod workspace_wait_expiry;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn workspace_becoming_ready_during_defer_does_not_strand_agent_startup() {
    let fixture = Fixture::new().await;
    let h = &fixture.bootstrap.harness;
    let waiting = fixture.bootstrap.admit(None).await;
    fixture.bootstrap.activate_sandbox().await;
    let (claimed, now) = fixture.claim(&waiting.id).await;
    let requests_before = h.backend.requests().await.len();
    *fixture.trace.publish_ready_workspace.lock().unwrap() =
        Some(fixture.bootstrap.ready_workspace.clone());

    let result = h
        .worker
        .execute_claimed_for_test(claimed.clone(), now)
        .await;
    let workspace = h
        .store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.status, WorkspaceStatus::Ready);
    result.unwrap();
    assert_bound(&fixture, &claimed, &workspace, requests_before).await;
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn expired_recovery_read_leaves_the_workspace_for_a_new_agent_claim() {
    let fixture = Fixture::new().await;
    let h = &fixture.bootstrap.harness;
    let waiting = fixture.bootstrap.admit(None).await;
    fixture.bootstrap.activate_sandbox().await;
    let (claimed, now) = fixture.claim_for(&waiting.id, Duration::from_secs(5)).await;
    let lease = claimed.work.lease.as_ref().unwrap();
    let expiry = layer2_core::seconds_from_rfc3339(&lease.expires_at).unwrap();
    let requests_before = h.backend.requests().await.len();
    fixture.trace.bodies.store(0, Ordering::SeqCst);
    *fixture.trace.publish_ready_workspace.lock().unwrap() =
        Some(fixture.bootstrap.ready_workspace.clone());
    *fixture.trace.recovery_read.lock().unwrap() = Some(RecoveryRead {
        // The first read belongs to the invalidated defer publication. Hold
        // the second, when the worker observes parents for its recovery.
        workspace_reads_remaining: 2,
        claim_expires_at: SystemTime::UNIX_EPOCH + Duration::from_secs(expiry),
    });

    h.worker
        .execute_claimed_for_test(claimed.clone(), now)
        .await
        .unwrap();

    assert!(fixture.trace.recovery_read.lock().unwrap().is_none());
    assert_eq!(h.stored(&claimed.id).await, claimed);
    let worktree = h
        .store
        .get_worktree(&claimed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert!(worktree.base_commit.is_empty());
    let workspace = h
        .store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.status, WorkspaceStatus::Ready);
    assert_eq!(h.backend.requests().await.len(), requests_before);

    let (successor, now) = fixture.claim(&waiting.id).await;
    assert!(successor.work.lease.as_ref().unwrap().fence > lease.fence);
    h.worker
        .execute_claimed_for_test(successor, now)
        .await
        .unwrap();
    assert_bound(&fixture, &claimed, &workspace, requests_before).await;
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn workspace_wait_requeue_rebuilds_after_a_concurrent_workspace_revision() {
    let fixture = Fixture::new().await;
    let h = &fixture.bootstrap.harness;
    let waiting = fixture.bootstrap.admit(Some("queued prompt")).await;
    let (claimed, now) = fixture.claim(&waiting.id).await;
    let requests_before = h.backend.requests().await.len();
    let workspace = h
        .store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    fixture.trace.bodies.store(0, Ordering::SeqCst);
    *fixture.trace.workspace_advance.lock().unwrap() = Some(WorkspaceAdvance {
        id: workspace.id.clone(),
        transaction: 1,
    });

    let result = h
        .worker
        .execute_claimed_for_test(claimed.clone(), now)
        .await;
    let updated = h.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(updated.revision, workspace.revision + 1);
    result.unwrap();
    assert_eq!(fixture.trace.bodies.load(Ordering::SeqCst), 2);
    let deferred = h.stored(&claimed.id).await;
    assert_eq!(deferred.status, AgentStatus::Starting);
    assert_eq!(
        deferred.operation_lease().map(|lease| lease.op_kind),
        Some(MajorOpKind::StartAgent)
    );
    assert!(deferred.has_no_runtime_effects());
    assert!(deferred.work.lease.is_none());
    assert_eq!(deferred.work.ready_at, deferred.updated_at);
    assert_eq!(
        deferred.conversation.first_message,
        claimed.conversation.first_message
    );
    assert_eq!(h.backend.requests().await.len(), requests_before);
    fixture.bootstrap.ready().await;
    let (next_claim, now) = fixture.claim(&waiting.id).await;
    h.worker
        .execute_claimed_for_test(next_claim, now)
        .await
        .unwrap();
    let ready = h.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_bound(&fixture, &claimed, &ready, requests_before).await;
    fixture.cleanup().await;
}

#[path = "workspace_wait_contention.rs"]
mod workspace_wait_contention;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn wait_binding_rebuilds_after_a_concurrent_workspace_revision() {
    let fixture = Fixture::new().await;
    let h = &fixture.bootstrap.harness;
    let waiting = fixture.bootstrap.admit(Some("queued prompt")).await;
    fixture.bootstrap.ready().await;
    let (claimed, now) = fixture.claim(&waiting.id).await;
    let requests_before = h.backend.requests().await.len();
    let workspace = h
        .store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    fixture.trace.bodies.store(0, Ordering::SeqCst);
    *fixture.trace.workspace_advance.lock().unwrap() = Some(WorkspaceAdvance {
        id: workspace.id.clone(),
        transaction: 1,
    });

    let result = h
        .worker
        .execute_claimed_for_test(claimed.clone(), now)
        .await;
    let current = h.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(current.revision, workspace.revision + 1);
    assert_eq!(
        current.next_worktree_number,
        workspace.next_worktree_number + 1
    );
    assert_eq!(fixture.trace.bodies.load(Ordering::SeqCst), 2);
    result.unwrap();
    assert_bound(&fixture, &claimed, &current, requests_before).await;
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn exhausted_wait_binding_releases_the_lease_and_is_discovered_again() {
    let fixture = Fixture::new().await;
    let h = &fixture.bootstrap.harness;
    let waiting = fixture.bootstrap.admit(Some("queued prompt")).await;
    fixture.bootstrap.ready().await;
    let (claimed, now) = fixture.claim(&waiting.id).await;
    let requests_before = h.backend.requests().await.len();
    let original_tree = h
        .store
        .get_worktree(&claimed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let original_workspace = h
        .store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    fixture.transient(doc! {"times": 5_i32}.into()).await;
    *fixture.trace.workspace_advance.lock().unwrap() = Some(WorkspaceAdvance {
        id: original_workspace.id.clone(),
        transaction: 6,
    });

    let result = h
        .worker
        .execute_claimed_for_test(claimed.clone(), now)
        .await;
    fixture.disable().await;
    result.unwrap();
    assert_eq!(fixture.trace.bodies.load(Ordering::SeqCst), 7);
    assert_eq!(fixture.trace.commits.load(Ordering::SeqCst), 1);
    let queued = h.stored(&claimed.id).await;
    assert_eq!(queued.status, AgentStatus::Starting);
    assert_eq!(
        queued.operation_lease().map(|lease| lease.op_kind),
        Some(MajorOpKind::StartAgent)
    );
    assert!(queued.has_no_runtime_effects());
    assert_eq!(queued.work.attempts, claimed.work.attempts + 1);
    assert!(queued.work.lease.is_none());
    assert_eq!(
        queued.conversation.first_message,
        claimed.conversation.first_message
    );
    assert_eq!(queued.conversation.last_seq, claimed.conversation.last_seq);
    assert_eq!(
        h.store
            .get_worktree(&claimed.worktree_id)
            .await
            .unwrap()
            .unwrap(),
        original_tree
    );
    assert_eq!(h.backend.requests().await.len(), requests_before);
    let published_at = layer2_core::seconds_from_rfc3339(&queued.updated_at).unwrap();
    let ready_at = layer2_core::seconds_from_rfc3339(&queued.work.ready_at).unwrap();
    assert_eq!(ready_at, published_at + 1);
    assert!(queued.work.ready_at < claimed.work.lease.as_ref().unwrap().expires_at);
    let due = SystemTime::UNIX_EPOCH + Duration::from_secs(ready_at);
    let store = Arc::new(
        MongoSandboxStore::open(&fixture.admin, &fixture.database)
            .await
            .unwrap(),
    );
    let registry = Arc::new(LiveAgentRegistry::default());
    let successor = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: h.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: registry.clone(),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store, registry),
        },
        AgentWorkerConfig::new("bootstrap-successor", DEPLOYMENT_ID),
    );
    assert!(!successor
        .run_one(&claimed.id, due - Duration::from_secs(1))
        .await
        .unwrap());
    assert_eq!(h.stored(&claimed.id).await, queued);
    assert_eq!(
        successor.due_work(due, 10).await.unwrap(),
        vec![claimed.id.clone()]
    );
    assert!(successor.run_one(&claimed.id, due).await.unwrap());
    let workspace = h
        .store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.revision, original_workspace.revision + 1);
    assert_bound(&fixture, &claimed, &workspace, requests_before).await;
    let advanced = h.stored(&claimed.id).await;
    assert_eq!(advanced.work.next_fence, claimed.work.next_fence + 1);
    let tree = h
        .store
        .get_worktree(&claimed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.revision, original_tree.revision + 1);
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn wait_binding_preserves_claim_when_workspace_cleanup_owns_the_parent() {
    let fixture = Fixture::new().await;
    let h = &fixture.bootstrap.harness;
    let waiting = fixture.bootstrap.admit(None).await;
    fixture.bootstrap.ready().await;
    let claim = fixture
        .claim_startup(&waiting, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let claimed = h.stored(&waiting.id).await;
    let requests_before = h.backend.requests().await.len();
    // Simulate cleanup admitted after the Agent claim, with a newer parent
    // revision. The new revision cannot authorize publishing through custody.
    let update = fixture
        .admin
        .database(&fixture.database)
        .collection::<Document>("workspaces")
        .update_one(
            doc! {"_id": claimed.workspace_id.as_str()},
            doc! {
                "$set": {"owned_workspace_cleanup_admission_v1": {"pending": true}},
                "$inc": {"revision": 1_i64, "record.revision": 1_i64},
            },
        )
        .await
        .unwrap();
    assert_eq!(update.matched_count, 1);
    fixture.trace.bodies.store(0, Ordering::SeqCst);
    assert!(h
        .store
        .startup_custody(&claim, Some(&claim.lease))
        .await
        .unwrap()
        .is_none());
    assert!(fixture
        .claim_startup(&waiting, Some(waiting.revision))
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .is_none());
    assert_eq!(fixture.trace.bodies.load(Ordering::SeqCst), 2);
    assert_eq!(h.stored(&claimed.id).await, claimed);
    assert_eq!(
        h.store.get_worktree(&waiting.worktree_id).await.unwrap(),
        Some(claim.worktree)
    );
    assert_eq!(h.backend.requests().await.len(), requests_before);
    fixture.cleanup().await;
}

async fn assert_bound(
    fixture: &Fixture,
    claimed: &Agent,
    workspace: &Workspace,
    requests_before: usize,
) {
    let h = &fixture.bootstrap.harness;
    let agent = h.stored(&claimed.id).await;
    assert_eq!(agent.status, AgentStatus::Starting);
    assert_eq!(
        agent.operation_lease().map(|lease| lease.op_kind),
        Some(MajorOpKind::StartAgent)
    );
    assert!(agent.has_no_runtime_effects());
    assert!(agent.work.lease.is_none());
    assert_eq!(
        agent.conversation.first_message,
        claimed.conversation.first_message
    );
    let tree = h
        .store
        .get_worktree(&claimed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Creating);
    assert_eq!(Some(&tree.base_commit), workspace.resolved_commit.as_ref());
    let logs = h.store.agent_log(&claimed.id, 0, 100).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::ConversationOpened { .. }))
            .count(),
        0
    );
    assert!(agent.work.original_open.is_none());
    assert_eq!(h.backend.requests().await.len(), requests_before);
}
