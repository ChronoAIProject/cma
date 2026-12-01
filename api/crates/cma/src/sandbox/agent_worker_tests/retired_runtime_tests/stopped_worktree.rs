use super::paused_stop::stop_lease;
use super::*;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStopRequest, WorkspaceWorkerStore};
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

async fn retain_worktree_intent(
    harness: &Harness<impl FixtureStore>,
    starting: &Agent,
    at: SystemTime,
) -> (AgentStartupClaim, AgentCleanupDebt) {
    let worktree = harness
        .store
        .get_worktree(&starting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(worktree.status, WorktreeStatus::Creating);
    let shard_id = layer2_core::sandbox_shard_id(starting.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "startup-worker",
        protocol: PROTOCOL_VERSION,
        buckets: std::slice::from_ref(&shard_id),
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: starting.id.clone(),
        sandbox_id: starting.sandbox_id.clone(),
        shard_id,
        placement_revision: scope.placement_revision,
    };
    let claim = harness
        .store
        .claim_in(&scope, &candidate, at, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
    assert_eq!(claim.lease.phase, OpExecPhase::Executing);
    assert_eq!(claim.worktree.id, worktree.id);
    let request = WorktreeRequest::new(
        format!(
            "worktree:{}:{}:add:v1",
            harness.workspace.name, worktree.name
        ),
        harness.workspace.name.clone(),
        worktree.name.clone(),
        worktree.base_commit.clone(),
    );
    let debt = AgentCleanupDebt::worktree(request.operation_id, request.request_sha256);
    // The stored debt represents an interrupted first-Worktree effect from
    // before Open could prepare both resources atomically.
    let mut pending = harness.stored(&starting.id).await;
    let expected = pending.revision;
    pending.work.cleanup_debt.push(debt.clone());
    pending.revision += 1;
    harness.store.save_agent(expected, pending).await.unwrap();
    (claim, debt)
}

async fn stop_during_first_worktree(
    harness: &Harness<impl FixtureStore>,
    record_intent: bool,
) -> Agent {
    let starting = harness.admit("interrupted-worktree", Vec::new()).await;
    assert_eq!(starting.status, AgentStatus::Starting);
    let at = harness.now + Duration::from_secs(5);
    let retained = if record_intent {
        Some(retain_worktree_intent(harness, &starting, harness.now).await)
    } else {
        None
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
    let admitted = harness.stored(&starting.id).await;
    let stop = stop_lease(&admitted);
    let close_at = if let Some((claim, _)) = &retained {
        assert!(stop.op_fence > claim.lease.op_fence);
        assert!(harness
            .store
            .startup_custody(claim, None)
            .await
            .unwrap()
            .is_none());
        let expires = SystemTime::UNIX_EPOCH
            + Duration::from_millis(u64::try_from(claim.lease.lease_until_ms).unwrap());
        if at < expires {
            assert!(!harness.worker.run_one(&starting.id, at).await.unwrap());
            assert_eq!(harness.stored(&starting.id).await, admitted);
        }
        at.max(expires)
    } else {
        at
    };
    assert!(harness
        .worker
        .run_one(&starting.id, close_at)
        .await
        .unwrap());
    let stopped = harness.stored(&starting.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::SandboxRetired));
    let debt: Vec<_> = retained.into_iter().map(|(_, debt)| debt).collect();
    assert_eq!(stopped.work.cleanup_debt, debt);
    assert!(stopped.operation_lease().is_none());
    assert!(stopped.operation_fence() >= stop.op_fence);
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
    let original_delete = delete_lease(&deleting).clone();
    let tree = harness
        .store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let original_log = harness.store.agent_log(&stopped.id, 0, 100).await.unwrap();
    assert_eq!(
        deleting.conversation.last_seq,
        stopped.conversation.last_seq
    );
    for (delay, inventory_unavailable) in [(0, false), (60, true)] {
        harness
            .backend
            .set_inventory_unavailable(inventory_unavailable);
        let probe = harness.adapter.runtime_inventory().await;
        if inventory_unavailable {
            assert!(probe.is_err());
        } else {
            assert!(probe
                .unwrap()
                .iter()
                .any(|runtime| runtime.sandbox_id == parent.id.as_str()));
        }
        let now = at + Duration::from_secs(delay);
        assert!(harness.worker.run_one(&stopped.id, now).await.unwrap());
        let waiting = harness.stored(&stopped.id).await;
        let retry = delete_lease(&waiting);
        assert_eq!(retry.op_id, original_delete.op_id);
        assert_eq!(
            retry.originating_fence(),
            original_delete.originating_fence()
        );
        assert!(waiting.work.attempts > deleting.work.attempts);
        assert_eq!(waiting.work.cleanup_debt, stopped.work.cleanup_debt);
        assert_eq!(
            harness.store.get_worktree(&tree.id).await.unwrap(),
            Some(tree.clone())
        );
        assert_eq!(
            harness.store.agent_log(&stopped.id, 0, 100).await.unwrap(),
            original_log
        );
        assert_eq!(harness.backend.requests().await.len(), before);
    }
    harness.backend.set_inventory_unavailable(false);
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let before = harness.backend.requests().await.len();
    let at = at + Duration::from_secs(120);
    assert!(harness.worker.run_one(&stopped.id, at).await.unwrap());
    let deleted = harness.stored(&stopped.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert!(deleted.operation_lease().is_none());
    assert!(deleted.operation_fence() >= original_delete.op_fence);
    assert!(deleted.work.cleanup_debt.is_empty());
    assert_eq!(deleted.work.original_open, stopped.work.original_open);
    assert_eq!(deleted.stop_reason, stopped.stop_reason);
    assert_eq!(deleted.stopped_at, stopped.stopped_at);
    let log = harness.store.agent_log(&stopped.id, 0, 100).await.unwrap();
    assert_eq!(&log[..original_log.len()], original_log.as_slice());
    assert!(matches!(
        log.last().map(|entry| &entry.kind),
        Some(AgentLogKind::Deleted)
    ));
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

fn delete_lease(agent: &Agent) -> &ActiveOpLease {
    assert_eq!(agent.status, AgentStatus::Deleting);
    let lease = agent.operation_lease().expect("admitted Delete custody");
    assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert!(lease.op_fence > 0);
    lease
}
