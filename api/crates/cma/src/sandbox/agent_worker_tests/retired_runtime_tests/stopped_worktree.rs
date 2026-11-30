use super::*;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::sandbox::store::{AgentStopRequest, AgentWorkMutation, WorkspaceWorkerStore};
use layer2_core::sandbox::AgentCleanupDebt;
use layer3_adapter::WorktreeRequest;

#[tokio::test]
async fn workspace_removal_settles_stopped_first_worktree_after_retirement() {
    for record_intent in [true, false] {
        let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        let stopped = stop_during_first_worktree(&harness, record_intent).await;
        remove_after_retirement(&harness, &stopped, false).await;
    }
}

mod mongo {
    use super::*;
    use crate::store::{skill_result_test_support, MongoSandboxStore};
    use layer2_core::sandbox::store::AgentLogPublicationIdentity;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn workspace_removal_settles_stopped_first_worktree_in_both_log_formats() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        for segmented in [false, true] {
            let name = format!("cma_stopped_worktree_{}", uuid::Uuid::new_v4().simple());
            let store = Arc::new(
                MongoSandboxStore::open(&client, &name)
                    .await
                    .unwrap()
                    .with_segment_adoption_enabled(segmented),
            );
            let mut harness =
                Harness::with_store(store, Arc::new(EmptyAgentSkillResolver), 1).await;
            // Mongo fences publication against server time as well as the claim.
            harness.now = SystemTime::now();
            let stopped = stop_during_first_worktree(&harness, true).await;
            if segmented {
                skill_result_test_support::enable_segments(&harness.store, &stopped).await;
                harness
                    .store
                    .append_agent_log_keyed(
                        &stopped.id,
                        &AgentLogPublicationIdentity {
                            key: "stopped-worktree-adoption".into(),
                            fingerprint: [7; 32],
                            appended_at: rfc3339_at(harness.now + Duration::from_secs(9)),
                        },
                        AgentLogKind::AvailableCommandsSet {
                            commands: Vec::new(),
                        },
                    )
                    .await
                    .unwrap();
            }
            skill_result_test_support::assert_format(&harness.store, &stopped.id, segmented).await;
            let stopped = harness.stored(&stopped.id).await;
            remove_after_retirement(&harness, &stopped, true).await;
            client.database(&name).drop().await.unwrap();
        }
    }
}

async fn commit_worktree_intent(
    harness: &Harness<impl FixtureStore>,
    starting: &Agent,
    lease_end: SystemTime,
) -> AgentCleanupDebt {
    let worktree = harness
        .store
        .get_worktree(&starting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(worktree.status, WorktreeStatus::Creating);
    let at = harness.now;
    let claimed = harness
        .store
        .claim_agent_work(
            &starting.id,
            "startup-worker",
            rfc3339_at(at),
            rfc3339_at(lease_end),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.work.step, AgentWorkStep::AddWorktree);
    let request = WorktreeRequest::new(
        format!(
            "worktree:{}:{}:add:v1",
            harness.workspace.name, worktree.name
        ),
        harness.workspace.name.clone(),
        worktree.name.clone(),
        worktree.base_commit.clone(),
    );
    let debt = AgentCleanupDebt {
        step: AgentWorkStep::AddWorktree,
        operation_id: request.operation_id,
        request_sha256: request.request_sha256,
    };
    let mut pending = claimed.clone();
    pending.work.cleanup_debt.push(debt.clone());
    pending.revision += 1;
    harness
        .store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: claimed.revision,
            holder: "startup-worker".into(),
            fence: claimed.work.lease.unwrap().fence,
            agent: pending,
            worktree: None,
            appended_at: rfc3339_at(at),
            sandbox_event: None,
            agent_logs: vec![],
        })
        .await
        .unwrap();
    debt
}

async fn stop_during_first_worktree(
    harness: &Harness<impl FixtureStore>,
    record_intent: bool,
) -> Agent {
    let starting = harness.admit("interrupted-worktree", Vec::new()).await;
    assert_eq!(starting.status, AgentStatus::Starting);
    let at = harness.now + Duration::from_secs(5);
    let (close_at, debt) = if record_intent {
        let lease_end = harness.now + Duration::from_secs(8);
        let debt = commit_worktree_intent(harness, &starting, lease_end).await;
        (lease_end, vec![debt])
    } else {
        (at, vec![])
    };
    let mut sandbox = harness
        .store
        .get_sandbox(&starting.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    sandbox.begin_retirement(rfc3339_at(at)).unwrap();
    harness.store.save_sandbox(revision, sandbox).await.unwrap();
    let pending = harness.stored(&starting.id).await;
    harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&pending),
            reason: AgentStopReason::SandboxRetired,
            requested_at: rfc3339_at(at),
        })
        .await
        .unwrap();
    harness
        .store
        .begin_workspace_removal(
            &harness.workspace.id,
            &harness.workspace.owner,
            rfc3339_at(at),
        )
        .await
        .unwrap();
    assert!(harness.worker.run_one(&starting.id, at).await.unwrap());
    let fenced = harness.stored(&starting.id).await;
    assert_eq!(fenced.work.step, AgentWorkStep::CloseProcess);
    assert_eq!(fenced.work.ready_at, rfc3339_at(close_at));
    if record_intent {
        assert!(!harness.worker.run_one(&starting.id, at).await.unwrap());
    }
    for _ in 0..2 {
        assert!(harness
            .worker
            .run_one(&starting.id, close_at)
            .await
            .unwrap());
    }
    let stopped = harness.stored(&starting.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::SandboxRetired));
    assert_eq!(stopped.work.cleanup_debt, debt);
    assert_eq!(
        harness
            .store
            .get_worktree(&stopped.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Failed
    );
    stopped
}

async fn remove_after_retirement(
    harness: &Harness<impl FixtureStore + WorkspaceWorkerStore>,
    stopped: &Agent,
    requires_server_time: bool,
) {
    completed_retirement(harness, false, true).await;
    let parent = harness
        .store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.status, SandboxStatus::Retired);
    let before = harness.backend.requests().await.len();
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
        },
        WorkspaceWorkerConfig::new("retired-cleanup", DEPLOYMENT_ID),
    );
    let workspace_due = harness.now + Duration::from_secs(11);
    let at = workspace_due;
    if requires_server_time {
        wait_for_workspace_due(workspace_due).await;
    }
    assert!(worker.run_one(&harness.workspace.id, at).await.unwrap());
    let deleting = harness.stored(&stopped.id).await;
    assert_eq!(deleting.work.step, AgentWorkStep::EnsureProcessClosed);
    for (delay, inventory_unavailable, class) in [
        (0, false, "retired_runtime_present"),
        (60, true, "agent_cleanup_unavailable"),
    ] {
        harness
            .backend
            .set_inventory_unavailable(inventory_unavailable);
        let now = at + Duration::from_secs(delay);
        assert!(harness.worker.run_one(&stopped.id, now).await.unwrap());
        let waiting = harness.stored(&stopped.id).await;
        assert_eq!(waiting.status, AgentStatus::Stopped);
        assert_eq!(waiting.work.step, AgentWorkStep::EnsureProcessClosed);
        assert_eq!(waiting.work.cleanup_debt, stopped.work.cleanup_debt);
        let log = harness.store.agent_log(&stopped.id, 0, 100).await.unwrap();
        assert!(
            matches!(log.last().map(|entry| &entry.kind),
                Some(AgentLogKind::WorkStepFailed { step: AgentWorkStep::EnsureProcessClosed, failure })
                    if failure.class == class),
            "expected {class}, got {:?}",
            log.last().map(|entry| &entry.kind)
        );
        assert_eq!(harness.backend.requests().await.len(), before);
    }
    harness.backend.set_inventory_unavailable(false);
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let before = harness.backend.requests().await.len();
    let at = at + Duration::from_secs(120);
    for next in [
        AgentWorkStep::RemoveHome,
        AgentWorkStep::RemoveWorktree,
        AgentWorkStep::PublishDeleted,
        AgentWorkStep::None,
    ] {
        assert!(harness.worker.run_one(&stopped.id, at).await.unwrap());
        let agent = harness.stored(&stopped.id).await;
        if agent.work.step != next {
            let log = harness.store.agent_log(&stopped.id, 0, 100).await.unwrap();
            panic!(
                "expected {next:?}, got {:?} with last event {:?}",
                agent.work.step,
                log.last().map(|entry| &entry.kind)
            );
        }
        if matches!(
            next,
            AgentWorkStep::RemoveHome | AgentWorkStep::RemoveWorktree
        ) {
            assert_eq!(agent.work.cleanup_debt, stopped.work.cleanup_debt);
        } else {
            assert!(agent.work.cleanup_debt.is_empty());
        }
        assert_eq!(agent.work.receipts, stopped.work.receipts);
        assert_eq!(agent.stop_reason, stopped.stop_reason);
        assert_eq!(agent.stopped_at, stopped.stopped_at);
    }
    assert_eq!(
        harness.stored(&stopped.id).await.status,
        AgentStatus::Deleted
    );
    assert_eq!(
        harness
            .store
            .get_worktree(&stopped.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    let at = at + Duration::from_secs(60);
    assert!(!harness.worker.run_one(&stopped.id, at).await.unwrap());
    if requires_server_time {
        wait_for_workspace_due(workspace_due + Duration::from_secs(1)).await;
    }
    assert!(worker.run_one(&harness.workspace.id, at).await.unwrap());
    assert_eq!(
        harness
            .store
            .get_workspace(&harness.workspace.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Removed
    );
    assert_eq!(harness.backend.requests().await.len(), before);
}

async fn wait_for_workspace_due(due: SystemTime) {
    // Mongo accepts a Workspace claim only after the persisted due time on the server.
    if let Ok(wait) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait).await;
    }
}
