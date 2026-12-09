use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{AGENT_LOG_CAPACITY_FAILURE, NORMAL_AGENT_LOG_ENTRIES};
use layer2_core::{rfc3339_at, seconds_from_rfc3339};
use std::time::{Duration, UNIX_EPOCH};

fn at_millis(at: &str) -> i64 {
    i64::try_from(seconds_from_rfc3339(at).unwrap()).unwrap() * 1_000
}

fn fixture(kind: MajorOpKind) -> Agent {
    let mut current = conversation_agent_for_rules("agt_cleanup_retry_capacity");
    match kind {
        MajorOpKind::StopAgent => {
            current.status = AgentStatus::Stopping;
            current.requested_stop_reason = Some(AgentStopReason::Owner);
        }
        MajorOpKind::DeleteAgent => {
            current.status = AgentStatus::Deleting;
            current.stopped_at = Some(NOW.into());
            current.stop_reason = Some(AgentStopReason::Owner);
        }
        MajorOpKind::StartAgent => current.status = AgentStatus::Starting,
        MajorOpKind::Turn => current.status = AgentStatus::Working,
        _ => unreachable!("fixture requires an Agent operation"),
    }
    let lease = ActiveOpLease::successor(
        None,
        format!("capacity-retry:{}", current.id),
        kind,
        "worker".into(),
        at_millis(NOW),
    )
    .unwrap();
    current.hydrate_operation_lease(Some(lease));
    current.conversation.last_seq = NORMAL_AGENT_LOG_ENTRIES;
    current
}

fn capacity_failure() -> TypedFailure {
    TypedFailure {
        class: AGENT_LOG_CAPACITY_FAILURE.into(),
        detail: concat!(
            "Cleanup publication reached the normal Agent history limit. ",
            "The original cleanup request remains pending; no process or filesystem effect is claimed complete. ",
            "Inspect runtime access and retained recovery evidence. ",
            "Further retries retain timing and attempt counts without appending duplicate capacity diagnostics."
        )
        .into(),
    }
}

fn retained_tail(agent: &Agent) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: NOW.into(),
        kind: AgentLogKind::LifecycleCapacityExhausted {
            failure: capacity_failure(),
        },
    }
}

fn plan(
    current: &Agent,
    lease: &ActiveOpLease,
    observed: Option<&AgentLogEntry>,
    persisted: Option<&AgentLogEntry>,
    at: &str,
    ready_at: &str,
) -> Result<AgentWorkMutation, SandboxStoreError> {
    AgentWorkMutation::plan_scoped_capacity_retry(
        current,
        lease,
        (observed, persisted),
        &capacity_failure(),
        at,
        ready_at,
    )
}

#[test]
fn cleanup_capacity_retry_is_bounded_without_losing_attempts_or_effect_evidence() {
    for kind in [MajorOpKind::StopAgent, MajorOpKind::DeleteAgent] {
        let mut current = fixture(kind);
        let original = current.clone();
        let original_lease = original.operation_lease().unwrap();
        let tail = retained_tail(&current);
        let epoch = seconds_from_rfc3339(NOW).unwrap();
        for attempt in 0..130 {
            let at = rfc3339_at(UNIX_EPOCH + Duration::from_secs(epoch + attempt * 60));
            let due = rfc3339_at(UNIX_EPOCH + Duration::from_secs(epoch + (attempt + 1) * 60));
            if attempt != 0 {
                let successor = current
                    .operation_lease()
                    .unwrap()
                    .reacquire_expired(at_millis(&at))
                    .unwrap();
                current.hydrate_operation_lease(Some(successor));
                current.revision += 1;
            }
            let lease = current.operation_lease().unwrap();
            let mutation = plan(&current, lease, Some(&tail), Some(&tail), &at, &due).unwrap();
            assert_eq!(mutation.expected_agent_revision, current.revision);
            assert_eq!(mutation.fence, lease.op_fence);
            assert_eq!(mutation.holder, lease.owner_member);
            assert_eq!(
                lease.originating_fence(),
                original_lease.originating_fence()
            );
            assert_eq!(lease.op_id, original_lease.op_id);
            assert_eq!(lease.deadline_at_ms, original_lease.deadline_at_ms);
            assert!(mutation.agent_logs.is_empty());
            assert!(mutation.worktree.is_none());
            assert!(mutation.sandbox_event.is_none());
            assert_eq!(mutation.agent.work.attempts, attempt as u32 + 1);
            assert_eq!(mutation.agent.work.ready_at, due);
            assert_eq!(mutation.agent.operation_lease(), Some(lease));
            assert_eq!(mutation.agent.work.receipts, original.work.receipts);
            assert_eq!(mutation.agent.work.cleanup_debt, original.work.cleanup_debt);
            assert_eq!(mutation.agent.status, original.status);
            current = mutation.agent;
        }
        assert_eq!(current.conversation, original.conversation);
    }
}

#[test]
fn cleanup_capacity_retry_requires_exact_retained_marker_and_refuses_stale_replay() {
    let mut current = fixture(MajorOpKind::StopAgent);
    let previous = current.operation_lease().unwrap().clone();
    let tail = retained_tail(&current);
    let first = plan(&current, &previous, Some(&tail), Some(&tail), NOW, MINUTE).unwrap();
    current = first.agent;
    let successor = previous.reacquire_expired(at_millis(MINUTE)).unwrap();
    current.hydrate_operation_lease(Some(successor.clone()));
    current.revision += 1;
    let retry = plan(
        &current,
        &successor,
        Some(&tail),
        Some(&tail),
        MINUTE,
        TWO_MINUTES,
    )
    .unwrap();
    assert!(retry.agent_logs.is_empty());
    for variant in 0..5 {
        let mut invalid = tail.clone();
        let mut failure = capacity_failure();
        match variant {
            0 => invalid.agent_id = AgentId("agt_different".into()),
            1 => invalid.seq -= 1,
            2 => {
                invalid.kind = AgentLogKind::InitialPreparationFailed {
                    stage: layer2_core::sandbox::AgentPreparationStage::OpenConversation,
                    failure,
                };
            }
            3 => {
                failure.detail.push('!');
                invalid.kind = AgentLogKind::LifecycleCapacityExhausted { failure };
            }
            _ => {
                failure.class = "agent_runtime_unavailable".into();
                invalid.kind = AgentLogKind::LifecycleCapacityExhausted { failure };
            }
        }
        assert!(matches!(
            plan(
                &current,
                &successor,
                Some(&tail),
                Some(&invalid),
                MINUTE,
                TWO_MINUTES
            ),
            Err(SandboxStoreError::SequenceConflict)
        ));
    }
    assert!(matches!(
        plan(&current, &successor, Some(&tail), None, MINUTE, TWO_MINUTES),
        Err(SandboxStoreError::SequenceConflict)
    ));
    assert!(matches!(
        plan(
            &current,
            &previous,
            Some(&tail),
            Some(&tail),
            MINUTE,
            TWO_MINUTES
        ),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn cleanup_capacity_retry_rejects_expired_or_changed_authority() {
    let current = fixture(MajorOpKind::StopAgent);
    let lease = current.operation_lease().unwrap();
    let mut wrong_holder = lease.clone();
    wrong_holder.owner_member = "other".into();
    let mut wrong_fence = lease.clone();
    wrong_fence.op_fence += 1;
    let mut wrong_operation = lease.clone();
    wrong_operation.op_id.push_str(":successor");
    let tail = retained_tail(&current);
    for (lease, at, due) in [
        (&wrong_holder, NOW, MINUTE),
        (&wrong_fence, NOW, MINUTE),
        (&wrong_operation, NOW, MINUTE),
        (lease, MINUTE, TWO_MINUTES),
        (lease, NOW, NOW),
    ] {
        assert!(matches!(
            plan(&current, lease, Some(&tail), Some(&tail), at, due),
            Err(SandboxStoreError::Conflict)
        ));
    }
    for kind in [MajorOpKind::Turn, MajorOpKind::StartAgent] {
        let other = fixture(kind);
        assert!(matches!(
            plan(
                &other,
                other.operation_lease().unwrap(),
                Some(&tail),
                Some(&tail),
                NOW,
                MINUTE,
            ),
            Err(SandboxStoreError::Conflict)
        ));
    }
}

mod selection_tests;
