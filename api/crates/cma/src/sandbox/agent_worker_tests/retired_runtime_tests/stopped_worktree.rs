use super::super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::paused_stop::{
    park_parent, publish_retirement, release_original_home, seal_retirement, stop_lease,
    stop_request,
};
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::native_retire::RetirementPublication;
use crate::store::skill_result_test_support;
use layer2_core::agent_ownership::AgentPlacementTarget;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{AgentControlResult, AgentLogPublicationIdentity};
use layer2_core::sandbox::AgentCleanupDebt;
use layer3_adapter::WorktreeRequest;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_removal_settles_stopped_first_worktree_after_retirement() {
    for record_intent in [true, false] {
        let fixture = ScopedDeleteFixture::new().await;
        let stopped = stop_during_first_worktree(&fixture, record_intent).await;
        remove_after_retirement(&fixture, &stopped).await;
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn workspace_removal_settles_stopped_first_worktree_in_both_log_formats() {
    for segmented in [false, true] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let stopped = stop_during_first_worktree(&fixture, true).await;
        if segmented {
            skill_result_test_support::enable_segments(&harness.store, &stopped).await;
            harness
                .store
                .append_agent_log_keyed(
                    &stopped.id,
                    &AgentLogPublicationIdentity {
                        key: "stopped-worktree-adoption".into(),
                        fingerprint: [7; 32],
                        appended_at: layer2_core::now_rfc3339(),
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
        remove_after_retirement(&fixture, &stopped).await;
        fixture.database.drop().await.unwrap();
    }
}

async fn stop_during_first_worktree(fixture: &ScopedDeleteFixture, record_intent: bool) -> Agent {
    let harness = &fixture.harness;
    let mut starting = harness.admit("interrupted-worktree", Vec::new()).await;
    assert_eq!(starting.status, AgentStatus::Starting);
    let startup = fixture.lease(&starting.id).await;
    assert_eq!(startup.op_kind, MajorOpKind::StartAgent);
    let tree = harness
        .store
        .get_worktree(&starting.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Creating);
    if record_intent {
        // Restore the exact historical debt from before Open prepared both
        // resources atomically. The new store still carries this debt for retirement.
        let request = WorktreeRequest::new(
            format!("worktree:{}:{}:add:v1", harness.workspace.name, tree.name),
            harness.workspace.name.clone(),
            tree.name.clone(),
            tree.base_commit,
        );
        let revision = starting.revision;
        starting.work.cleanup_debt.push(AgentCleanupDebt::worktree(
            request.operation_id,
            request.request_sha256,
        ));
        starting.revision += 1;
        let authority = fixture
            .coordinator
            .acquire_target(&AgentPlacementTarget {
                agent_id: starting.id.clone(),
                sandbox_id: starting.sandbox_id.clone(),
            })
            .await
            .unwrap()
            .unwrap();
        authority
            .run(harness.store.save_agent(revision, starting.clone()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(harness.stored(&starting.id).await, starting);
    }
    let stopping = harness
        .store
        .schedule_agent_stop(stop_request(&starting, AgentStopReason::Owner))
        .await
        .unwrap()
        .into_agent();
    assert!(stop_lease(&stopping).op_fence > startup.op_fence);
    assert_eq!(stopping.work.cleanup_debt, starting.work.cleanup_debt);
    let candidate = fixture.candidate(&starting.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&starting.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    assert!(stopped.operation_lease().is_none());
    assert_eq!(stopped.work.cleanup_debt, starting.work.cleanup_debt);
    assert!(stopped.conversation.conversation_id.is_none());
    let tree = harness
        .store
        .get_worktree(&stopped.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.agent_id.as_ref(), Some(&stopped.id));
    assert!(matches!(
        tree.status,
        WorktreeStatus::Creating | WorktreeStatus::Failed
    ));
    stopped
}

async fn remove_after_retirement(fixture: &ScopedDeleteFixture, stopped: &Agent) {
    let harness = &fixture.harness;
    park_parent(harness, stopped, false).await;
    let original_log = harness.store.agent_log(&stopped.id, 0, 100).await.unwrap();
    let before = harness.backend.requests().await;
    let seal = seal_retirement(&harness.store, stopped).await;

    let deleted = harness.stored(&stopped.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(deleted.work.original_open, stopped.work.original_open);
    assert_eq!(deleted.stop_reason, stopped.stop_reason);
    assert_eq!(deleted.stopped_at, stopped.stopped_at);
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
    let log = harness.store.agent_log(&stopped.id, 0, 100).await.unwrap();
    assert!(log.starts_with(&original_log));
    assert_eq!(
        log.iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::Deleted))
            .count(),
        1
    );

    for unavailable in [false, true] {
        harness.backend.set_inventory_unavailable(unavailable);
        let inventory = harness.adapter.runtime_inventory().await;
        if unavailable {
            assert!(inventory.is_err());
        } else {
            assert!(inventory
                .unwrap()
                .iter()
                .any(|runtime| runtime.sandbox_id == stopped.sandbox_id.as_str()));
        }
        assert_eq!(
            publish_retirement(&harness.store, &seal).await,
            RetirementPublication::Pending
        );
        assert!(matches!(
            harness.store.schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&deleted),
                requested_at: layer2_core::now_rfc3339(),
            }).await.unwrap(),
            AgentControlResult::Existing(replayed) if replayed == deleted
        ));
        assert_eq!(
            harness.store.agent_log(&stopped.id, 0, 100).await.unwrap(),
            log
        );
        assert_eq!(harness.backend.requests().await, before);
    }
    harness.backend.set_inventory_unavailable(false);
    harness.adapter.teardown(&harness.runtime).await.unwrap();
    let after_teardown = harness.backend.requests().await;
    release_original_home(harness, &seal).await;
    assert!(matches!(
        publish_retirement(&harness.store, &seal).await,
        RetirementPublication::Retired { .. }
    ));
    let parent = harness
        .store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.status, SandboxStatus::Retired);
    assert!(parent.lifecycle.home.is_none_or(|home| home.released));
    assert_eq!(harness.backend.requests().await, after_teardown);
    assert_eq!(
        harness.store.agent_log(&stopped.id, 0, 100).await.unwrap(),
        log
    );
}
