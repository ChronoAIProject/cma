use super::*;
use crate::agent_ownership::{PROTOCOL_VERSION, ScopedCandidate, WorkScope};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::store::{AgentStartupPublication, AgentStartupReady};
use std::time::SystemTime;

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
    let mut claimed = store
        .claim_agent_work(
            &scheduled.id,
            "stop-worker",
            MINUTE.into(),
            TWO_MINUTES.into(),
        )
        .await
        .unwrap()
        .unwrap();
    claimed.work.step = AgentWorkStep::PublishStopped;
    replace_agent(&store, claimed.clone());
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    let mut stopped = claimed.clone();
    stopped
        .work
        .advance(
            "stop-worker",
            fence,
            AgentWorkStep::None,
            TWO_MINUTES.into(),
        )
        .unwrap();
    stopped
        .transition(
            AgentStatus::Stopped,
            TWO_MINUTES.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    stopped.conversation.last_seq += 1;
    let mut failed_worktree = creation.worktree;
    let expected_worktree_revision = failed_worktree.revision;
    failed_worktree.transition(WorktreeStatus::Failed).unwrap();
    store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: claimed.revision,
            holder: "stop-worker".into(),
            fence,
            agent: stopped.clone(),
            worktree: Some(VersionedWorktree {
                expected_revision: expected_worktree_revision,
                worktree: failed_worktree,
            }),
            appended_at: TWO_MINUTES.into(),
            sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
                agent_id: stopped.id.clone(),
                from: AgentStatus::Starting,
                to: AgentStatus::Stopped,
            }),
            agent_logs: vec![AgentLogKind::Stopped {
                reason: AgentStopReason::Owner.as_str().into(),
            }],
        })
        .await
        .unwrap();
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
    ready.work.schedule(AgentWorkStep::None, NOW.into());
    replace_worktree_status(&store, &ready, WorktreeStatus::Ready);
    replace_agent(&store, ready.clone());
    let scheduled = store
        .schedule_agent_stop(stop_request(&ready, AgentStopReason::Owner))
        .await
        .unwrap()
        .into_agent();
    let mut claimed = store
        .claim_agent_work(
            &scheduled.id,
            "stop-worker",
            MINUTE.into(),
            TWO_MINUTES.into(),
        )
        .await
        .unwrap()
        .unwrap();
    claimed.work.step = AgentWorkStep::PublishStopped;
    replace_agent(&store, claimed.clone());
    let fence = claimed.work.lease.as_ref().unwrap().fence;

    let mut wrong = claimed.clone();
    wrong
        .work
        .advance(
            "stop-worker",
            fence,
            AgentWorkStep::None,
            TWO_MINUTES.into(),
        )
        .unwrap();
    wrong.status = AgentStatus::Stopped;
    wrong.requested_stop_reason = None;
    wrong.stop_reason = Some(AgentStopReason::Operator);
    wrong.stopped_at = Some(TWO_MINUTES.into());
    wrong.revision += 1;
    assert_eq!(
        store
            .commit_agent_work(AgentWorkMutation {
                expected_agent_revision: claimed.revision,
                holder: "stop-worker".into(),
                fence,
                agent: wrong,
                worktree: None,
                appended_at: TWO_MINUTES.into(),
                sandbox_event: None,
                agent_logs: vec![],
            })
            .await
            .unwrap_err(),
        SandboxStoreError::Conflict
    );

    let mut published = claimed.clone();
    published
        .work
        .advance(
            "stop-worker",
            fence,
            AgentWorkStep::None,
            TWO_MINUTES.into(),
        )
        .unwrap();
    published
        .transition(
            AgentStatus::Stopped,
            TWO_MINUTES.into(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    published.conversation.last_seq += 1;
    store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: claimed.revision,
            holder: "stop-worker".into(),
            fence,
            agent: published.clone(),
            worktree: None,
            appended_at: TWO_MINUTES.into(),
            sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
                agent_id: published.id.clone(),
                from: AgentStatus::Ready,
                to: AgentStatus::Stopped,
            }),
            agent_logs: vec![AgentLogKind::Stopped {
                reason: AgentStopReason::Owner.as_str().into(),
            }],
        })
        .await
        .unwrap();
    assert_eq!(
        store.get_agent(&published.id).await.unwrap(),
        Some(published)
    );
}

#[tokio::test]
async fn published_process_stop_skips_only_connection_leases_and_preserves_writer_drain() {
    use crate::sandbox::{AgentCleanupDebt, AgentWorkLease, AgentWorkReceipt};
    for step in [
        AgentWorkStep::PublishReady,
        AgentWorkStep::PublishConnection,
        AgentWorkStep::DispatchFirstMessage,
        AgentWorkStep::None,
        AgentWorkStep::AddWorktree,
        AgentWorkStep::MaterializeHome,
        AgentWorkStep::OpenConversation,
        AgentWorkStep::InstallSkill,
    ] {
        for has_debt in [false, true] {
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
            agent.work.step = step;
            agent.work.lease = Some(AgentWorkLease {
                holder: "previous".into(),
                fence: 1,
                expires_at: TWO_MINUTES.into(),
            });
            agent.work.receipts = vec![AgentWorkReceipt {
                step: AgentWorkStep::OpenConversation,
                operation_id: "completed-open".into(),
                request_sha256: "a".repeat(64),
                completed_at: NOW.into(),
            }];
            if has_debt {
                agent.work.cleanup_debt.push(AgentCleanupDebt {
                    step: AgentWorkStep::MaterializeHome,
                    operation_id: "incomplete-home".into(),
                    request_sha256: "b".repeat(64),
                });
            }
            replace_agent(&store, agent.clone());
            let stopped = store
                .schedule_agent_stop(stop_request(&agent, AgentStopReason::Owner))
                .await
                .unwrap()
                .into_agent();
            let safe = !has_debt
                && matches!(
                    step,
                    AgentWorkStep::PublishReady
                        | AgentWorkStep::PublishConnection
                        | AgentWorkStep::DispatchFirstMessage
                        | AgentWorkStep::None
                );
            assert_eq!(
                stopped.work.cleanup_not_before.as_deref(),
                if safe { None } else { Some(TWO_MINUTES) },
                "{step:?}, debt={has_debt}"
            );
            assert_eq!(stopped.work.ready_at, MINUTE);
            assert!(stopped.work.lease.is_none());
        }
    }
}
