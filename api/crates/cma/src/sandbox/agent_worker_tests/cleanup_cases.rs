use super::*;

#[tokio::test]
async fn terminal_runtime_rejection_fails_agent_and_worktree_atomically() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("rejected", Vec::new()).await;
    harness.backend.fail_next(
        WireOperation::AddWorktree,
        "quota_rejected",
        "runtime rejected the worktree",
    );

    harness.run(&agent.id, harness.now).await;
    let failed = harness.stored(&agent.id).await;
    let worktree = harness
        .store
        .get_worktree(&failed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert_eq!(failed.work.step, AgentWorkStep::None);
    assert_eq!(worktree.status, WorktreeStatus::Failed);
    assert_eq!(
        failed
            .failure
            .as_ref()
            .map(|failure| failure.class.as_str()),
        Some("agent_runtime_rejected")
    );
    let logs = harness.store.agent_log(&agent.id, 0, 20).await.unwrap();
    assert!(matches!(
        logs.last().map(|entry| &entry.kind),
        Some(AgentLogKind::WorkStepFailed {
            step: AgentWorkStep::AddWorktree,
            ..
        })
    ));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stop_retains_resources_then_delete_removes_them_in_runtime_order() {
    use super::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let agent = harness.admit("cleanup", Vec::new()).await;
    assert_eq!(
        fixture.run(&fixture.candidate(&agent.id).await).await,
        ScheduleOutcome::Completed
    );
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let target = Harness::target(&ready);
    let slot = AgentSlot::new(agent.id.as_str());
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let checkout = (harness.workspace.name.clone(), worktree.name);
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(
        fixture.run(&fixture.candidate(&agent.id).await).await,
        ScheduleOutcome::Completed
    );
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert!(harness.registry.resolve(&target).is_none());
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!snapshot.agents.contains_key(&slot));
    assert!(snapshot.homes.contains_key(&slot));
    assert!(snapshot.worktrees.contains_key(&checkout));
    let stop = fixture.lease(&agent.id).await;
    let acknowledgement = harness
        .store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(acknowledgement.stop.operation_id, stop.op_id);
    assert_eq!(
        Some(&acknowledgement.conversation_id),
        ready.conversation.conversation_id.as_ref()
    );

    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(
        fixture.run(&fixture.candidate(&agent.id).await).await,
        ScheduleOutcome::Completed
    );
    let deleted = harness.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(deleted.work.step, AgentWorkStep::None);
    let delete = fixture.lease(&agent.id).await;
    assert!(delete.op_fence > stop.op_fence);
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(worktree.status, WorktreeStatus::Removed);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!snapshot.agents.contains_key(&slot));
    assert!(!snapshot.homes.contains_key(&slot));
    assert!(!snapshot.worktrees.contains_key(&checkout));
    let logs = harness.store.agent_log(&agent.id, 0, 40).await.unwrap();
    let stopped_index = logs
        .iter()
        .position(|entry| matches!(entry.kind, AgentLogKind::Stopped { .. }))
        .unwrap();
    let deleted_index = logs
        .iter()
        .position(|entry| matches!(entry.kind, AgentLogKind::Deleted))
        .unwrap();
    assert!(stopped_index < deleted_index);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
async fn deletion_after_rejected_creation_compensates_durable_intent() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("failed-cleanup", Vec::new()).await;
    harness.backend.fail_next(
        WireOperation::AddWorktree,
        "request_rejected",
        "worktree was never created",
    );
    harness.run(&agent.id, harness.now).await;
    let failed = harness.stored(&agent.id).await;
    let before = harness.backend.requests().await.len();
    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&failed),
            requested_at: rfc3339_at(harness.now + Duration::from_secs(5)),
        })
        .await
        .unwrap();

    for _ in 0..4 {
        assert!(harness
            .worker
            .run_one(&agent.id, harness.now + Duration::from_secs(5))
            .await
            .unwrap());
    }
    let deleted = harness.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert!(deleted.work.cleanup_debt.is_empty());
    assert_eq!(
        harness
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    assert_eq!(
        harness.backend.requests().await[before..]
            .iter()
            .map(|(_, request)| request.operation())
            .collect::<Vec<_>>(),
        [WireOperation::RemoveWorktree]
    );
}

#[tokio::test]
async fn stop_and_delete_before_startup_skip_every_runtime_agent_resource() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("early-stop", Vec::new()).await;
    let before = harness.backend.requests().await.len();
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&agent),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(harness.now + Duration::from_secs(5)),
        })
        .await
        .unwrap();
    for _ in 0..3 {
        assert!(harness
            .worker
            .run_one(&agent.id, harness.now + Duration::from_secs(5))
            .await
            .unwrap());
    }
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(
        harness
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Failed
    );
    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: rfc3339_at(harness.now + Duration::from_secs(10)),
        })
        .await
        .unwrap();
    for _ in 0..4 {
        assert!(harness
            .worker
            .run_one(&agent.id, harness.now + Duration::from_secs(10))
            .await
            .unwrap());
    }
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Deleted);
    assert!(harness.backend.requests().await[before..].is_empty());
}
