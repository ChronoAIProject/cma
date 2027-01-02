use super::*;
use crate::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::store::AgentWorkerStore;
use crate::sandbox::store::{AgentStartupPublication, AgentStartupReady};
use layer3_adapter::wire::v4::{StopAgentReceipt, StopAgentResponse};
use std::time::SystemTime;

#[tokio::test]
async fn memory_restart_refuses_without_changing_the_stopped_agent() {
    use crate::sandbox::store::AgentRestartRequest;
    use crate::{Authorization, Caller, Capability, OperationClaim};
    use std::time::Duration;

    let store = ready_store(1).await;
    let creation = created(
        store
            .admit_agent(admission("restart-refusal"))
            .await
            .unwrap(),
    );
    let stopped = terminal_agent(creation.agent, AgentStatus::Stopped);
    replace_agent(&store, stopped.clone());
    let request = AgentRestartRequest {
        target: AgentControlTarget::from(&stopped),
        caller: Caller::new(
            stopped.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        claim: OperationClaim::new(
            stopped.owner.clone(),
            format!("agent:owner-restart:{}", stopped.id),
            "restart-refusal",
            [1; 32],
            SystemTime::UNIX_EPOCH,
            Duration::ZERO,
        ),
        observed_process: None,
        requested_at: MINUTE.into(),
    };
    assert_eq!(
        store.schedule_agent_restart(request).await.unwrap_err(),
        AgentControlStoreError::Conflict
    );
    assert_eq!(store.get_agent(&stopped.id).await.unwrap(), Some(stopped));
}

#[tokio::test]
async fn agent_control_stop_admits_active_children_without_publishing_terminal_state() {
    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
    ] {
        let store = ready_store(1).await;
        let creation = created(store.admit_agent(admission(status.name())).await.unwrap());
        let mut original = creation.agent;
        original.status = status;
        original.work.settle(NOW.into());
        replace_agent(&store, original.clone());

        let result = store
            .schedule_agent_stop(stop_request(&original, AgentStopReason::Owner))
            .await
            .unwrap();
        let AgentControlResult::Scheduled(scheduled) = result else {
            panic!("first stop request was not scheduled");
        };
        assert_eq!(scheduled.status, AgentStatus::Stopping);
        let lease = scheduled.operation_lease().unwrap();
        assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
        assert_eq!(lease.phase, OpExecPhase::Executing);
        assert!(lease.op_fence > original.operation_fence());
        assert_eq!(
            scheduled.requested_stop_reason,
            Some(AgentStopReason::Owner)
        );
        assert_eq!(scheduled.stop_reason, None);
        assert_eq!(scheduled.stopped_at, None);
        assert_eq!(scheduled.deleted_at, None);
        assert_eq!(scheduled.updated_at, MINUTE);
        assert_eq!(scheduled.revision, original.revision + 1);
    }
}

#[tokio::test]
async fn agent_control_stop_replays_only_during_active_stop_work_and_rejects_changed_reason() {
    let store = ready_store(1).await;
    let creation = created(store.admit_agent(admission("stop-replay")).await.unwrap());
    let request = stop_request(&creation.agent, AgentStopReason::Owner);
    let scheduled = store
        .schedule_agent_stop(request.clone())
        .await
        .unwrap()
        .into_agent();

    assert_eq!(
        store.schedule_agent_stop(request.clone()).await.unwrap(),
        AgentControlResult::Existing(scheduled.clone())
    );
    let mut changed = request;
    changed.reason = AgentStopReason::Operator;
    assert_eq!(
        store.schedule_agent_stop(changed).await.unwrap_err(),
        AgentControlStoreError::StopReasonConflict
    );

    let stopped = terminal_agent(scheduled.clone(), AgentStatus::Stopped);
    replace_agent(&store, stopped.clone());
    assert_eq!(
        store
            .schedule_agent_stop(stop_request(&stopped, AgentStopReason::Owner))
            .await
            .unwrap(),
        AgentControlResult::Existing(stopped),
    );

    for status in [AgentStatus::Failed, AgentStatus::Deleted] {
        let completed = terminal_agent(scheduled.clone(), status);
        replace_agent(&store, completed.clone());
        assert_eq!(
            store
                .schedule_agent_stop(stop_request(&completed, AgentStopReason::Owner))
                .await
                .unwrap_err(),
            AgentControlStoreError::StatusConflict { status },
        );
    }
}

#[tokio::test]
async fn agent_control_stop_rejects_unrelated_or_rollback_custody() {
    let store = ready_store(1).await;
    let creation = created(store.admit_agent(admission("stop-custody")).await.unwrap());
    for (kind, phase) in [
        (MajorOpKind::RestartAgent, OpExecPhase::Executing),
        (MajorOpKind::StopAgent, OpExecPhase::FencingRollback),
    ] {
        let mut pending = creation.agent.clone();
        pending.status = AgentStatus::Stopping;
        pending.requested_stop_reason = Some(AgentStopReason::Owner);
        let mut lease =
            ActiveOpLease::successor(None, "other-control".into(), kind, "worker".into(), 0)
                .unwrap();
        lease.phase = phase;
        pending.hydrate_operation_lease(Some(lease));
        replace_agent(&store, pending.clone());
        assert!(matches!(
            store
                .schedule_agent_stop(stop_request(&pending, AgentStopReason::Owner))
                .await,
            Err(AgentControlStoreError::Corrupt(_)),
        ));
        assert_eq!(store.get_agent(&pending.id).await.unwrap(), Some(pending));
    }
}

#[tokio::test]
async fn agent_control_stop_clears_authority_and_fences_the_prior_worker_commit() {
    let store = ready_store(1).await;
    super::super::startup_commands::bind_fixture_runtime(
        store.lock().sandboxes.values_mut().next().unwrap(),
    );
    let creation = created(store.admit_agent(admission("stop-fence")).await.unwrap());
    let id = &creation.agent.id;
    let sandbox_id = &creation.agent.sandbox_id;
    let shard = crate::sandbox_shard_id(sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: "startup-worker",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 1,
    };
    let candidate = ScopedCandidate {
        id: id.clone(),
        sandbox_id: sandbox_id.clone(),
        shard_id: shard,
        placement_revision: scope.placement_revision,
    };
    let now = SystemTime::now();
    let claim = store
        .claim_in(&scope, &candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let effect = claim
        .lease
        .effect_keys(id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let proof = AgentStartupReady {
        agent_id: id.clone(),
        effect_key: effect.to_string(),
        open_request_sha256: "a".repeat(64),
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: "fixture-conversation".into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: format!("cma/{}-{effect}", claim.worktree.name),
        worktree_base_commit: claim.worktree.base_commit.clone(),
    };
    let scheduled = store
        .schedule_agent_stop(stop_request(&claim.agent, AgentStopReason::Owner))
        .await
        .unwrap()
        .into_agent();
    let stop = scheduled.operation_lease().unwrap();
    assert_eq!(scheduled.status, AgentStatus::Stopping);
    assert_eq!(stop.op_kind, MajorOpKind::StopAgent);
    assert!(stop.op_fence > claim.lease.op_fence);
    assert_ne!(stop.op_id, claim.lease.op_id);
    assert!(matches!(
        store
            .publish_startup_ready(&claim, &proof, &crate::rfc3339_at(now))
            .await
            .unwrap(),
        AgentStartupPublication::StaleFence | AgentStartupPublication::Superseded,
    ));
    assert_eq!(store.get_agent(id).await.unwrap(), Some(scheduled));
}

#[tokio::test]
async fn settled_stop_replays_only_for_the_original_reason() {
    let store = ready_store(1).await;
    let creation = created(store.admit_agent(admission("settled-stop")).await.unwrap());
    let stopped = terminal_agent(creation.agent, AgentStatus::Stopped);
    replace_agent(&store, stopped.clone());
    assert_eq!(
        store
            .schedule_agent_stop(stop_request(&stopped, AgentStopReason::Owner))
            .await
            .unwrap(),
        AgentControlResult::Existing(stopped.clone()),
    );
    assert_eq!(
        store
            .schedule_agent_stop(stop_request(&stopped, AgentStopReason::Operator))
            .await
            .unwrap_err(),
        AgentControlStoreError::StopReasonConflict,
    );
    assert_eq!(store.get_agent(&stopped.id).await.unwrap(), Some(stopped));
}

#[tokio::test]
async fn agent_control_starting_agent_can_publish_stopped_without_a_conversation() {
    let store = ready_store(1).await;
    let creation = created(
        store
            .admit_agent(admission("stop-before-conversation"))
            .await
            .unwrap(),
    );
    let scheduled = store
        .schedule_agent_stop(stop_request(&creation.agent, AgentStopReason::Owner))
        .await
        .unwrap()
        .into_agent();
    let (claimed, at) = claim_control(&store, scheduled, "stop-worker");
    let (mutation, receipt) = stop_publication(&claimed, Some(creation.worktree), &at);
    let stopped = mutation.agent.clone();
    let mut process_still_running = receipt.clone();
    process_still_running.receipt.live_processes = 1;
    assert_eq!(
        store.commit_agent_stop(mutation.clone(), &process_still_running),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&claimed.id).await.unwrap(),
        Some(claimed.clone())
    );
    store.commit_agent_stop(mutation, &receipt).unwrap();
    assert_eq!(stopped.conversation.conversation_id, None);
    assert_eq!(store.get_agent(&stopped.id).await.unwrap(), Some(stopped));
}

#[tokio::test]
async fn agent_control_worker_must_publish_the_exact_requested_stop_reason() {
    let store = ready_store(1).await;
    let creation = created(
        store
            .admit_agent(admission("stop-reason-fence"))
            .await
            .unwrap(),
    );
    let mut ready = creation.agent;
    ready.status = AgentStatus::Ready;
    ready.conversation.conversation_id = Some("conversation-control".into());
    ready.conversation.runtime_generation = Some(1);
    ready.ready_at = Some(NOW.into());
    ready.work.settle(NOW.into());
    replace_worktree_status(&store, &ready, WorktreeStatus::Ready);
    replace_agent(&store, ready.clone());
    let scheduled = store
        .schedule_agent_stop(stop_request(&ready, AgentStopReason::Owner))
        .await
        .unwrap()
        .into_agent();
    let (claimed, at) = claim_control(&store, scheduled, "stop-worker");
    let (mutation, receipt) = stop_publication(&claimed, None, &at);
    let mut wrong = mutation.clone();
    wrong.agent.stop_reason = Some(AgentStopReason::Operator);
    wrong.agent_logs = vec![AgentLogKind::Stopped {
        reason: AgentStopReason::Operator.as_str().into(),
    }];
    assert_eq!(
        store.commit_agent_stop(wrong, &receipt),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&claimed.id).await.unwrap(),
        Some(claimed.clone())
    );

    let published = mutation.agent.clone();
    store.commit_agent_stop(mutation, &receipt).unwrap();
    assert_eq!(
        store.get_agent(&published.id).await.unwrap(),
        Some(published)
    );
}

#[tokio::test]
async fn stopping_a_published_process_fences_prior_custody_and_retains_cleanup_debt() {
    use crate::sandbox::AgentCleanupDebt;
    let store = ready_store(1).await;
    let mut agent = created(
        store
            .admit_agent(admission("stop-published"))
            .await
            .unwrap(),
    )
    .agent;
    agent.status = AgentStatus::Ready;
    agent.conversation.conversation_id = Some("existing-conversation".into());
    agent.conversation.runtime_generation = Some(1);
    let previous = ActiveOpLease::successor(
        None,
        "previous-turn".into(),
        MajorOpKind::Turn,
        "prior-member".into(),
        0,
    )
    .unwrap();
    let debt = AgentCleanupDebt::open("indeterminate-open".into(), "b".repeat(64));
    agent.work.cleanup_debt.push(debt.clone());
    agent.hydrate_operation_lease(Some(previous.clone()));
    replace_agent(&store, agent.clone());

    let stopping = store
        .schedule_agent_stop(stop_request(&agent, AgentStopReason::Owner))
        .await
        .unwrap()
        .into_agent();
    let lease = stopping.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    assert_eq!(lease.op_fence, previous.op_fence + 1);
    assert_ne!(lease.op_id, previous.op_id);
    assert_eq!(stopping.work.cleanup_debt, [debt]);
    assert_eq!(stopping.conversation, agent.conversation);
    assert_eq!(store.get_agent(&stopping.id).await.unwrap(), Some(stopping));
}

fn stop_publication(
    current: &Agent,
    tree: Option<crate::sandbox::Worktree>,
    at: &str,
) -> (AgentWorkMutation, StopAgentResponse) {
    let lease = current.operation_lease().unwrap();
    let response = StopAgentResponse::new(
        lease.op_fence,
        StopAgentReceipt {
            rt_op_id: lease
                .effect_keys(current.id.as_str())
                .supervisor_operation_key("stop_agent")
                .to_string(),
            slot: layer3_adapter::AgentSlot::new(current.id.as_str()),
            live_processes: 0,
        },
    );
    let mut next = current.clone();
    next.work.settle(at.into());
    next.transition(
        AgentStatus::Stopped,
        at.into(),
        Some(AgentStopReason::Owner),
    )
    .unwrap();
    next.conversation.last_seq += 1;
    let worktree = tree.map(|mut tree| {
        let expected_revision = tree.revision;
        tree.transition(WorktreeStatus::Failed).unwrap();
        VersionedWorktree {
            expected_revision,
            worktree: tree,
        }
    });
    let mutation = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: next,
        worktree,
        appended_at: at.into(),
        sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
            agent_id: current.id.clone(),
            from: AgentStatus::Stopping,
            to: AgentStatus::Stopped,
        }),
        agent_logs: vec![AgentLogKind::Stopped {
            reason: AgentStopReason::Owner.as_str().into(),
        }],
    };
    (mutation, response)
}
