use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer3_adapter::wire::v4::{PurgeAgentSlotReceipt, PurgeAgentSlotResponse};

#[tokio::test]
async fn agent_control_delete_admits_quiescent_or_preemptible_agents() {
    for status in [
        AgentStatus::Starting,
        AgentStatus::Paused,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Failed,
    ] {
        let store = ready_store(1).await;
        let creation = created(store.admit_agent(admission(status.name())).await.unwrap());
        let mut original = terminal_agent(creation.agent, status);
        if status == AgentStatus::Restarting {
            let previous = ActiveOpLease::successor(
                None,
                "previous-control".into(),
                MajorOpKind::RestartAgent,
                "worker".into(),
                0,
            )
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
        AgentStatus::Stopping,
    ] {
        let store = ready_store(1).await;
        let creation = created(store.admit_agent(admission(status.name())).await.unwrap());
        let mut agent = creation.agent;
        agent.status = status;
        agent.work.settle(NOW.into());
        if status == AgentStatus::Stopping {
            // An unfinished Stop on an Active parent settles before Delete.
            agent.requested_stop_reason = Some(AgentStopReason::Owner);
            let stop = ActiveOpLease::successor(
                None,
                "previous-control".into(),
                MajorOpKind::StopAgent,
                "worker".into(),
                0,
            )
            .unwrap();
            agent.hydrate_operation_lease(Some(stop));
        }
        replace_agent(&store, agent.clone());
        assert_eq!(
            store
                .schedule_agent_delete(delete_request(&agent))
                .await
                .unwrap_err(),
            AgentControlStoreError::StatusConflict { status }
        );
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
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

#[tokio::test]
async fn terminal_predecessor_with_foreign_custody_cannot_admit_delete() {
    let store = ready_store(1).await;
    let creation = created(
        store
            .admit_agent(admission("delete-foreign-custody"))
            .await
            .unwrap(),
    );
    let mut stopped = terminal_agent(creation.agent, AgentStatus::Stopped);
    stopped.hydrate_operation_lease(Some(
        ActiveOpLease::successor(
            None,
            "unrelated-start".into(),
            MajorOpKind::StartAgent,
            "worker".into(),
            0,
        )
        .unwrap(),
    ));
    replace_agent(&store, stopped.clone());
    assert_eq!(
        store
            .schedule_agent_delete(delete_request(&stopped))
            .await
            .unwrap_err(),
        AgentControlStoreError::WorkConflict {
            op_kind: MajorOpKind::StartAgent
        },
    );
    assert_eq!(store.get_agent(&stopped.id).await.unwrap(), Some(stopped));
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
    let (claimed, at) = claim_control(&store, scheduled, "delete-worker");
    let (mutation, receipt) = delete_publication(&claimed, &creation.worktree, &at);
    let deleted = mutation.agent.clone();
    store.commit_agent_delete(mutation, &receipt).unwrap();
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

    let (claimed, at) = claim_control(&store, scheduled, "delete-worker");
    let (mutation, receipt) = delete_publication(&claimed, &creation.worktree, &at);
    let deleted = mutation.agent.clone();
    let mut stale = receipt.clone();
    stale.authority_fence -= 1;
    assert_eq!(
        store.commit_agent_delete(mutation.clone(), &stale),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&claimed.id).await.unwrap(),
        Some(claimed.clone())
    );
    assert_eq!(store.agent_log(&claimed.id, 0, 10).await.unwrap().len(), 1);
    assert!(
        !store
            .lock()
            .agent_delete_witnesses
            .contains_key(&claimed.id)
    );
    let mut wrong_slot = receipt.clone();
    wrong_slot.receipt.slot = layer3_adapter::AgentSlot::new("another-agent");
    let mut wrong_operation = receipt.clone();
    wrong_operation.receipt.rt_op_id.push_str("-successor");
    let mut wrong_event = mutation.clone();
    wrong_event.sandbox_event = None;
    let mut wrong_worktree = mutation.clone();
    wrong_worktree.worktree.as_mut().unwrap().expected_revision += 1;
    let mut duplicate_log = mutation.clone();
    duplicate_log.agent_logs.push(AgentLogKind::Deleted);
    for (proposed, received) in [
        (mutation.clone(), &wrong_slot),
        (mutation.clone(), &wrong_operation),
        (wrong_event, &receipt),
        (wrong_worktree, &receipt),
        (duplicate_log, &receipt),
    ] {
        assert_eq!(
            store.commit_agent_delete(proposed, received),
            Err(SandboxStoreError::Conflict)
        );
    }
    {
        let state = store.lock();
        assert_eq!(state.agents.get(&claimed.id), Some(&claimed));
        assert_eq!(
            state.worktrees.get(&claimed.worktree_id),
            Some(&creation.worktree)
        );
        assert_eq!(state.agent_logs[&claimed.id].len(), 1);
        assert!(!state.agent_delete_witnesses.contains_key(&claimed.id));
    }
    let replay = mutation.clone();
    store.commit_agent_delete(mutation, &receipt).unwrap();

    assert_eq!(
        store.commit_agent_delete(replay, &receipt),
        Err(SandboxStoreError::Conflict)
    );

    let logs = store.agent_log(&deleted.id, 0, 10).await.unwrap();
    assert_eq!(logs.len(), 2);
    assert!(matches!(logs[0].kind, AgentLogKind::Created { .. }));
    assert_eq!(logs[1].kind, AgentLogKind::Deleted);
    {
        let state = store.lock();
        let tree = &state.worktrees[&deleted.worktree_id];
        let witness = &state.agent_delete_witnesses[&deleted.id];
        assert_eq!(tree.status, WorktreeStatus::Removed);
        assert_eq!(&witness.lease, claimed.operation_lease().unwrap());
        assert_eq!(witness.agent_revision, deleted.revision);
        assert_eq!(witness.worktree_id, tree.id);
        assert_eq!(witness.worktree_revision, tree.revision);
        assert_eq!(witness.terminal_seq, logs[1].seq);
        assert_eq!(witness.terminal_seq, deleted.conversation.last_seq);
    }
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

fn delete_publication(
    current: &Agent,
    tree: &crate::sandbox::Worktree,
    at: &str,
) -> (AgentWorkMutation, PurgeAgentSlotResponse) {
    let lease = current.operation_lease().unwrap();
    let response = PurgeAgentSlotResponse::new(
        lease.op_fence,
        PurgeAgentSlotReceipt {
            rt_op_id: lease
                .effect_keys(current.id.as_str())
                .supervisor_operation_key("purge_agent_slot")
                .to_string(),
            slot: layer3_adapter::AgentSlot::new(current.id.as_str()),
        },
    );
    let mut next = current.clone();
    next.work.cleanup_debt.clear();
    next.work.settle(at.into());
    next.transition(AgentStatus::Deleted, at.into(), None)
        .unwrap();
    next.conversation.last_seq += 1;
    let mut removed = tree.clone();
    removed.status = WorktreeStatus::Removed;
    removed.revision += 1;
    let mutation = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: next,
        worktree: Some(VersionedWorktree {
            expected_revision: tree.revision,
            worktree: removed,
        }),
        appended_at: at.into(),
        sandbox_event: Some(SandboxEventKind::AgentDeleted {
            agent_id: current.id.clone(),
        }),
        agent_logs: vec![AgentLogKind::Deleted],
    };
    (mutation, response)
}
