use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::store::{
    AGENT_RUNTIME_LEDGER_HOLD, AGENT_RUNTIME_LEDGER_HOLD_DETAIL, AGENT_RUNTIME_STARTUP_HOLD,
    AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
};
use crate::sandbox::AgentLogEntry;

#[test]
fn scoped_hold_keeps_numbered_authority_and_reuses_only_the_exact_tail() {
    for (kind, status) in [
        (MajorOpKind::StartAgent, AgentStatus::Starting),
        (MajorOpKind::StopAgent, AgentStatus::Stopping),
        (MajorOpKind::DeleteAgent, AgentStatus::Deleting),
    ] {
        let (mut current, _) = claimed_operation(kind, status, WorktreeStatus::Creating);
        current.conversation.last_seq = 10_000;
        let lease = current.operation_lease().unwrap();
        let failure = if kind == MajorOpKind::StartAgent {
            TypedFailure {
                class: AGENT_RUNTIME_STARTUP_HOLD.into(),
                detail: AGENT_RUNTIME_STARTUP_HOLD_DETAIL.into(),
            }
        } else {
            TypedFailure {
                class: AGENT_RUNTIME_LEDGER_HOLD.into(),
                detail: AGENT_RUNTIME_LEDGER_HOLD_DETAIL.into(),
            }
        };
        let tail = AgentLogEntry {
            agent_id: current.id.clone(),
            seq: current.conversation.last_seq,
            appended_at: NOW.into(),
            kind: AgentLogKind::LifecycleCapacityExhausted {
                failure: failure.clone(),
            },
        };
        let retry = AgentWorkMutation::plan_scoped_capacity_retry(
            &current,
            lease,
            (Some(&tail), Some(&tail)),
            &failure,
            AT,
            RETRY_AT,
        )
        .unwrap();
        let mut malformed = failure.clone();
        malformed.detail.push('!');
        assert!(matches!(
            AgentWorkMutation::plan_scoped_capacity_retry(
                &current,
                lease,
                (Some(&tail), Some(&tail)),
                &malformed,
                AT,
                RETRY_AT
            ),
            Err(SandboxStoreError::Conflict)
        ));
        if kind != MajorOpKind::StartAgent {
            let startup_hold = TypedFailure {
                class: AGENT_RUNTIME_STARTUP_HOLD.into(),
                detail: AGENT_RUNTIME_STARTUP_HOLD_DETAIL.into(),
            };
            assert!(matches!(
                AgentWorkMutation::plan_scoped_capacity_retry(
                    &current,
                    lease,
                    (Some(&tail), Some(&tail)),
                    &startup_hold,
                    AT,
                    RETRY_AT
                ),
                Err(SandboxStoreError::Conflict)
            ));
        }
        assert_eq!(retry.agent.status, current.status);
        assert_eq!(retry.agent.operation_lease(), Some(lease));
        assert_eq!(retry.agent.work.attempts, current.work.attempts + 1);
        assert_eq!(retry.agent.work.ready_at, RETRY_AT);
        assert_eq!(retry.agent.conversation.last_seq, 10_000);
        assert!(retry.agent_logs.is_empty());
        assert!(retry.sandbox_event.is_none());
        assert!(retry.worktree.is_none());

        let mut wrong = tail.clone();
        wrong.seq -= 1;
        assert!(matches!(
            AgentWorkMutation::plan_scoped_retry(
                &current,
                lease,
                Some(&wrong),
                Some(&wrong),
                AT,
                RETRY_AT
            ),
            Err(SandboxStoreError::SequenceConflict)
        ));
        assert!(matches!(
            AgentWorkMutation::plan_scoped_retry(&current, lease, Some(&tail), None, AT, RETRY_AT),
            Err(SandboxStoreError::SequenceConflict)
        ));
    }
}

#[test]
fn changing_hold_class_or_startup_stage_requires_a_fresh_tail_observation() {
    let (mut current, _) = claimed_operation(
        MajorOpKind::StartAgent,
        AgentStatus::Starting,
        WorktreeStatus::Creating,
    );
    current.conversation.last_seq = 10_000;
    let lease = current.operation_lease().unwrap();
    let startup = marker(
        &current,
        AgentPreparationStage::OpenConversation,
        AGENT_RUNTIME_STARTUP_HOLD,
    );
    let ledger = marker(
        &current,
        AgentPreparationStage::OpenConversation,
        AGENT_RUNTIME_LEDGER_HOLD,
    );
    let other_stage = marker(
        &current,
        AgentPreparationStage::MaterializeHome,
        AGENT_RUNTIME_STARTUP_HOLD,
    );
    for (observed, actual) in [
        (&startup, &ledger),
        (&ledger, &startup),
        (&startup, &other_stage),
    ] {
        assert!(matches!(
            AgentWorkMutation::plan_scoped_retry(
                &current,
                lease,
                Some(observed),
                Some(actual),
                AT,
                RETRY_AT
            ),
            Err(SandboxStoreError::SequenceConflict)
        ));
        let retry = AgentWorkMutation::plan_scoped_retry(
            &current,
            lease,
            Some(actual),
            Some(actual),
            AT,
            RETRY_AT,
        )
        .unwrap();
        assert!(retry.agent_logs.is_empty());
        assert_eq!(
            retry.agent.conversation.last_seq,
            current.conversation.last_seq
        );
    }
}

fn marker(agent: &Agent, stage: AgentPreparationStage, class: &str) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: NOW.into(),
        kind: AgentLogKind::InitialPreparationFailed {
            stage,
            failure: typed(class),
        },
    }
}

fn claimed_operation(
    kind: MajorOpKind,
    status: AgentStatus,
    worktree_status: WorktreeStatus,
) -> (Agent, Worktree) {
    let (mut current, worktree) = claimed(AgentWorkStep::OpenConversation, status, worktree_status);
    let at_ms = i64::try_from(crate::seconds_from_rfc3339(AT).unwrap()).unwrap() * 1_000;
    let lease =
        ActiveOpLease::successor(None, "retry-operation".into(), kind, "worker".into(), at_ms)
            .unwrap();
    current.hydrate_operation_lease(Some(lease));
    (current, worktree)
}
