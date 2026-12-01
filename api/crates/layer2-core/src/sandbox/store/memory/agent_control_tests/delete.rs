use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};

#[tokio::test]
async fn agent_control_delete_admits_quiescent_or_preemptible_agents() {
    for status in [
        AgentStatus::Starting,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Failed,
    ] {
        let store = ready_store(1).await;
        let creation = created(store.admit_agent(admission(status.name())).await.unwrap());
        let mut original = terminal_agent(creation.agent, status);
        if matches!(status, AgentStatus::Stopping | AgentStatus::Restarting) {
            let kind = if status == AgentStatus::Stopping {
                MajorOpKind::StopAgent
            } else {
                MajorOpKind::RestartAgent
            };
            let previous =
                ActiveOpLease::successor(None, "previous-control".into(), kind, "worker".into(), 0)
                    .unwrap();
            original.hydrate_operation_lease(Some(previous));
        }
        replace_agent(&store, original.clone());
        let scheduled = store
            .schedule_agent_delete(delete_request(&original))
            .await
            .unwrap()
            .into_agent();
        assert_eq!(scheduled.status, AgentStatus::Deleting);
        assert_eq!(scheduled.deleted_at, None);
        let lease = scheduled.operation_lease().unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::DeleteAgent);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        assert!(lease.op_fence > original.operation_fence());
        assert_eq!(scheduled.updated_at, MINUTE);
        assert_eq!(scheduled.revision, original.revision + 1);
        assert_eq!(scheduled.stop_reason, original.stop_reason);
        assert_eq!(scheduled.failure, original.failure);
    }

    for status in [
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        let store = ready_store(1).await;
        let creation = created(store.admit_agent(admission(status.name())).await.unwrap());
        let mut agent = creation.agent;
        agent.status = status;
        agent.work.settle(NOW.into());
        replace_agent(&store, agent.clone());
        assert_eq!(
            store
                .schedule_agent_delete(delete_request(&agent))
                .await
                .unwrap_err(),
            AgentControlStoreError::StatusConflict { status }
        );
    }
}

#[tokio::test]
async fn agent_control_delete_replays_the_admitted_lease_and_already_deleted() {
    let store = ready_store(1).await;
    let creation = created(store.admit_agent(admission("delete-replay")).await.unwrap());
    let stopped = terminal_agent(creation.agent, AgentStatus::Stopped);
    replace_agent(&store, stopped.clone());
    let request = delete_request(&stopped);
    let pending = store
        .schedule_agent_delete(request.clone())
        .await
        .unwrap()
        .into_agent();
    assert_eq!(pending.status, AgentStatus::Deleting);
    assert_eq!(
        store.schedule_agent_delete(request).await.unwrap(),
        AgentControlResult::Existing(pending.clone()),
    );
    assert_eq!(
        store
            .schedule_agent_delete(delete_request(&pending))
            .await
            .unwrap(),
        AgentControlResult::Existing(pending.clone()),
    );

    let deleted = terminal_agent(pending, AgentStatus::Deleted);
    replace_agent(&store, deleted.clone());
    assert_eq!(
        store
            .schedule_agent_delete(delete_request(&deleted))
            .await
            .unwrap(),
        AgentControlResult::Existing(deleted),
    );
}

#[tokio::test]
async fn agent_control_delete_cannot_replay_foreign_or_rollback_custody() {
    let store = ready_store(1).await;
    let creation = created(
        store
            .admit_agent(admission("delete-custody"))
            .await
            .unwrap(),
    );
    for (kind, phase) in [
        (MajorOpKind::StopAgent, OpExecPhase::Executing),
        (MajorOpKind::DeleteAgent, OpExecPhase::FencingRollback),
    ] {
        let mut agent = terminal_agent(creation.agent.clone(), AgentStatus::Deleting);
        let mut lease =
            ActiveOpLease::successor(None, "custody".into(), kind, "worker".into(), 0).unwrap();
        lease.phase = phase;
        agent.hydrate_operation_lease(Some(lease));
        replace_agent(&store, agent.clone());

        assert!(matches!(
            store.schedule_agent_delete(delete_request(&agent)).await,
            Err(AgentControlStoreError::Corrupt(_)),
        ));
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agent_control_concurrent_identical_delete_requests_mutate_once() {
    let store = Arc::new(ready_store(1).await);
    let creation = created(store.admit_agent(admission("delete-race")).await.unwrap());
    let stopped = terminal_agent(creation.agent, AgentStatus::Stopped);
    replace_agent(&store, stopped.clone());
    let request = delete_request(&stopped);
    let mut tasks = Vec::new();
    for _ in 0..32 {
        let store = Arc::clone(&store);
        let request = request.clone();
        tasks.push(tokio::spawn(async move {
            store.schedule_agent_delete(request).await.unwrap()
        }));
    }
    let mut scheduled = 0;
    for task in tasks {
        if matches!(task.await.unwrap(), AgentControlResult::Scheduled(_)) {
            scheduled += 1;
        }
    }
    assert_eq!(scheduled, 1);
    let stored = store.get_agent(&stopped.id).await.unwrap().unwrap();
    assert_eq!(stored.revision, stopped.revision + 1);
    assert_eq!(stored.status, AgentStatus::Deleting);
    assert_eq!(
        stored.operation_lease().unwrap().op_kind,
        MajorOpKind::DeleteAgent
    );
}

#[tokio::test]
async fn agent_control_failed_agent_can_publish_deleted_without_a_conversation() {
    let store = ready_store(1).await;
    let creation = created(
        store
            .admit_agent(admission("delete-before-conversation"))
            .await
            .unwrap(),
    );
    let failed = terminal_agent(creation.agent, AgentStatus::Failed);
    replace_agent(&store, failed.clone());
    let scheduled = store
        .schedule_agent_delete(delete_request(&failed))
        .await
        .unwrap()
        .into_agent();
    let mut claimed = store
        .claim_agent_work(
            &scheduled.id,
            "delete-worker",
            MINUTE.into(),
            TWO_MINUTES.into(),
        )
        .await
        .unwrap()
        .unwrap();
    claimed.work.step = AgentWorkStep::PublishDeleted;
    replace_worktree_status(&store, &claimed, WorktreeStatus::Removed);
    replace_agent(&store, claimed.clone());
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    let mut deleted = claimed.clone();
    deleted
        .work
        .advance(
            "delete-worker",
            fence,
            AgentWorkStep::None,
            TWO_MINUTES.into(),
        )
        .unwrap();
    deleted
        .transition(AgentStatus::Deleted, TWO_MINUTES.into(), None)
        .unwrap();
    deleted.conversation.last_seq += 1;
    store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: claimed.revision,
            holder: "delete-worker".into(),
            fence,
            agent: deleted.clone(),
            worktree: None,
            appended_at: TWO_MINUTES.into(),
            sandbox_event: Some(SandboxEventKind::AgentDeleted {
                agent_id: deleted.id.clone(),
            }),
            agent_logs: vec![AgentLogKind::Deleted],
        })
        .await
        .unwrap();
    assert_eq!(deleted.conversation.conversation_id, None);
    assert_eq!(store.get_agent(&deleted.id).await.unwrap(), Some(deleted));
}

#[tokio::test]
async fn agent_control_delete_keeps_logs_through_scheduling_and_terminal_publication() {
    let store = ready_store(1).await;
    let creation = created(store.admit_agent(admission("delete-logs")).await.unwrap());
    let stopped = terminal_agent(creation.agent, AgentStatus::Stopped);
    replace_agent(&store, stopped.clone());
    let scheduled = store
        .schedule_agent_delete(delete_request(&stopped))
        .await
        .unwrap()
        .into_agent();
    assert_eq!(
        store.agent_log(&scheduled.id, 0, 10).await.unwrap().len(),
        1
    );

    let mut claimed = store
        .claim_agent_work(
            &scheduled.id,
            "delete-worker",
            MINUTE.into(),
            TWO_MINUTES.into(),
        )
        .await
        .unwrap()
        .unwrap();
    claimed.work.step = AgentWorkStep::PublishDeleted;
    replace_worktree_status(&store, &claimed, WorktreeStatus::Removed);
    replace_agent(&store, claimed.clone());
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    let mut deleted = claimed.clone();
    deleted
        .work
        .advance(
            "delete-worker",
            fence,
            AgentWorkStep::None,
            TWO_MINUTES.into(),
        )
        .unwrap();
    deleted
        .transition(AgentStatus::Deleted, TWO_MINUTES.into(), None)
        .unwrap();
    deleted.conversation.last_seq += 1;
    store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: claimed.revision,
            holder: "delete-worker".into(),
            fence,
            agent: deleted.clone(),
            worktree: None,
            appended_at: TWO_MINUTES.into(),
            sandbox_event: Some(SandboxEventKind::AgentDeleted {
                agent_id: deleted.id.clone(),
            }),
            agent_logs: vec![AgentLogKind::Deleted],
        })
        .await
        .unwrap();

    let logs = store.agent_log(&deleted.id, 0, 10).await.unwrap();
    assert_eq!(logs.len(), 2);
    assert!(matches!(logs[0].kind, AgentLogKind::Created { .. }));
    assert_eq!(logs[1].kind, AgentLogKind::Deleted);
    assert_eq!(
        store
            .schedule_agent_delete(delete_request(&deleted))
            .await
            .unwrap(),
        AgentControlResult::Existing(deleted)
    );
    assert_eq!(
        store.agent_log(&logs[0].agent_id, 0, 10).await.unwrap(),
        logs
    );
    assert_eq!(
        store
            .sandbox_events(&stopped.sandbox_id, 0, 10)
            .await
            .unwrap()
            .last()
            .unwrap()
            .kind,
        SandboxEventKind::AgentDeleted {
            agent_id: stopped.id
        }
    );
}
