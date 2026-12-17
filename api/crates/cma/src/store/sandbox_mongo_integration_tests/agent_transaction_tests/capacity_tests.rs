use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

pub(in crate::store) mod mongo;
mod retry_tests;
mod settlement;

#[test]
fn agent_log_reserves_allow_cleanup_completion_but_never_an_unbounded_retry() {
    for (kind, from, to, expected) in [
        (
            MajorOpKind::StopAgent,
            AgentStatus::Stopping,
            AgentStatus::Stopped,
            AppendCapacity::StopOrFailure,
        ),
        (
            MajorOpKind::DeleteAgent,
            AgentStatus::Deleting,
            AgentStatus::Deleted,
            AppendCapacity::Delete,
        ),
    ] {
        let mut current = conversation_agent_for_rules("agt_cleanup_capacity");
        current.status = from;
        current.work.settle(NOW.into());
        current.requested_stop_reason =
            (kind == MajorOpKind::StopAgent).then_some(AgentStopReason::Owner);
        if kind == MajorOpKind::DeleteAgent {
            current.stopped_at = Some(NOW.into());
            current.stop_reason = Some(AgentStopReason::Owner);
        }
        let admitted_ms =
            i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
        let lease =
            ActiveOpLease::successor(None, "cleanup".into(), kind, "worker".into(), admitted_ms)
                .unwrap();
        current.hydrate_operation_lease(Some(lease.clone()));
        let mut next = current.clone();
        next.work.settle(MINUTE.into());
        next.status = to;
        next.requested_stop_reason = None;
        next.updated_at = MINUTE.into();
        next.revision += 1;
        let (log, event) = if kind == MajorOpKind::StopAgent {
            next.stop_reason = Some(AgentStopReason::Owner);
            next.stopped_at = Some(MINUTE.into());
            (
                AgentLogKind::Stopped {
                    reason: "owner".into(),
                },
                SandboxEventKind::AgentStatusChanged {
                    agent_id: current.id.clone(),
                    from,
                    to,
                },
            )
        } else {
            next.deleted_at = Some(MINUTE.into());
            (
                AgentLogKind::Deleted,
                SandboxEventKind::AgentDeleted {
                    agent_id: current.id.clone(),
                },
            )
        };
        next.conversation.last_seq += 1;
        let mutation = AgentWorkMutation {
            expected_agent_revision: current.revision,
            holder: "worker".into(),
            fence: lease.op_fence,
            agent: next,
            worktree: None,
            appended_at: MINUTE.into(),
            sandbox_event: Some(event),
            agent_logs: vec![log.clone()],
        };
        assert_eq!(publication_capacity(&current, &mutation), expected);

        let mut retry = mutation.clone();
        retry.agent = current.clone();
        retry.agent.work.attempts += 1;
        retry.agent_logs = vec![AgentLogKind::LifecycleCapacityExhausted {
            failure: TypedFailure {
                class: "agent_runtime_unavailable".into(),
                detail: "The runtime is temporarily unavailable.".into(),
            },
        }];
        assert_eq!(
            publication_capacity(&current, &retry),
            AppendCapacity::Normal
        );

        let mut extra = mutation.clone();
        extra.agent_logs.push(log);
        assert_eq!(
            publication_capacity(&current, &extra),
            AppendCapacity::Normal
        );

        let mut skipped = mutation.clone();
        skipped.agent.status = from;
        assert_eq!(
            publication_capacity(&current, &skipped),
            AppendCapacity::Normal
        );

        let mut wrong_evidence = mutation;
        wrong_evidence.agent_logs = vec![AgentLogKind::ConversationGap { frames: 1 }];
        assert_eq!(
            publication_capacity(&current, &wrong_evidence),
            AppendCapacity::Normal
        );
    }
}

#[test]
fn agent_log_reconnect_does_not_consume_terminal_cleanup_headroom() {
    let mut current = conversation_agent_for_rules("agt_connection_capacity");
    current.work.settle(NOW.into());
    let mut next = current.clone();
    next.updated_at = MINUTE.into();
    let mutation = AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: "worker".into(),
        fence: current.operation_fence(),
        agent: next,
        worktree: None,
        appended_at: MINUTE.into(),
        sandbox_event: None,
        agent_logs: vec![AgentLogKind::ConversationOpened {
            conversation_id: current.conversation.conversation_id.clone().unwrap(),
            runtime_generation: current.conversation.runtime_generation.unwrap(),
        }],
    };
    assert_eq!(
        publication_capacity(&current, &mutation),
        AppendCapacity::Normal
    );
}
