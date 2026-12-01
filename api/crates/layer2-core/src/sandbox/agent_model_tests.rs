use super::{
    AgentStopReason, FirstMessageDelivery, FirstMessageFailure, FirstMessageRecord,
    QueuedAgentMessage,
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
};

const NOW: &str = "2026-09-05T00:00:00Z";
const LATER: &str = "2026-09-05T00:00:01Z";

#[test]
fn lifecycle_interruption_settles_the_original_task_once() {
    use super::AgentLogKind;
    use super::task_acceptance::{
        TaskAcceptance, TaskAcceptanceAction, TaskAcceptanceIntent, TaskAcceptanceReason,
        TaskAcceptanceVerdict, TaskRequirement, TaskRequirementEvidence,
    };
    use crate::ids::AgentCommandId;

    let mut agent = super::tests::agent();
    let turn = 7;
    let command = AgentCommandId("cmd_interrupted".into());
    let intent = TaskAcceptanceIntent {
        version: 1,
        action: TaskAcceptanceAction::Declare {
            requirements: vec![TaskRequirement {
                id: "summary".into(),
                required: true,
                evidence: TaskRequirementEvidence::PlanStep {
                    title: "Write summary".into(),
                },
            }],
        },
    };
    let conversation = &mut agent.conversation;
    conversation.active_turn = Some(turn);
    conversation.observations.task_acceptance =
        Some(TaskAcceptance::bind(None, &intent, &command, turn).unwrap());

    assert!(matches!(
        conversation.interrupt_active_turn(),
        Some(AgentLogKind::TurnInterrupted { turn_sequence }) if turn_sequence == turn
    ));
    assert_eq!(conversation.active_turn, None);
    let task = conversation.observations.task_acceptance.as_ref().unwrap();
    assert_eq!(task.task_id, command);
    assert_eq!(task.turn_sequence, turn);
    assert_eq!(
        task.verdict,
        TaskAcceptanceVerdict::NeedsAttention(TaskAcceptanceReason::Interrupted)
    );
    let settled = conversation.clone();
    assert!(conversation.interrupt_active_turn().is_none());
    assert_eq!(*conversation, settled);
}

fn failure(retryable: bool) -> FirstMessageFailure {
    FirstMessageFailure::new(
        "transport_lost",
        "the transport outcome is unknown",
        retryable,
        LATER,
    )
    .unwrap()
}

#[test]
fn stop_reasons_have_stable_log_names() {
    assert_eq!(AgentStopReason::Owner.as_str(), "owner");
    assert_eq!(AgentStopReason::Operator.as_str(), "operator");
    assert_eq!(AgentStopReason::RuntimeLost.as_str(), "runtime_lost");
    assert_eq!(AgentStopReason::SandboxRetired.as_str(), "sandbox_retired");
    assert_eq!(AgentStopReason::Failed.as_str(), "failed");
}

#[test]
fn first_message_walks_the_positive_evidence_states() {
    let mut record = FirstMessageRecord::new("launch-1", "Prove the theorem", NOW).unwrap();
    assert_eq!(record.state, FirstMessageDelivery::Queued);
    record.fence_dispatch(1, 7, LATER.into()).unwrap();
    assert_eq!(record.state, FirstMessageDelivery::DispatchFenced);
    record.mark_write_confirmed(LATER.into()).unwrap();
    assert_eq!(record.state, FirstMessageDelivery::WriteConfirmed);
    record.mark_execution_observed(LATER.into()).unwrap();
    assert_eq!(record.state, FirstMessageDelivery::ExecutionObserved);
    record.complete(LATER.into()).unwrap();
    assert_eq!(record.state, FirstMessageDelivery::Completed);
    assert!(record.is_terminal());
    assert!(record.validate().is_ok());
}

#[test]
fn ambiguous_dispatch_requires_exact_acknowledged_recovery() {
    let mut record = FirstMessageRecord::new("launch-2", "Inspect the proof", NOW).unwrap();
    record.fence_dispatch(1, 1, LATER.into()).unwrap();
    record.require_recovery(failure(false)).unwrap();
    assert_eq!(record.state, FirstMessageDelivery::RecoveryRequired);

    let digest = record.payload_sha256.clone();
    assert!(
        record
            .authorize_recovery(&digest, false, LATER.into())
            .is_err()
    );
    assert!(
        record
            .authorize_recovery(&"0".repeat(64), true, LATER.into())
            .is_err()
    );
    record
        .authorize_recovery(&digest, true, LATER.into())
        .unwrap();
    assert_eq!(record.state, FirstMessageDelivery::Queued);
    assert_eq!(record.recovery_generation, 1);
    assert_eq!(record.attempt, 1);
    assert!(record.turn_sequence.is_none());
}

#[test]
fn only_a_proven_pre_write_failure_can_reuse_the_turn_boundary() {
    let mut record = FirstMessageRecord::new("manual-1", "Continue", NOW).unwrap();
    record.fence_dispatch(4, 8, LATER.into()).unwrap();
    record.retry_after_pre_write_failure().unwrap();
    assert_eq!(record.state, FirstMessageDelivery::Queued);
    assert_eq!(record.turn_sequence, Some(4));
    assert!(record.fence_dispatch(5, 9, LATER.into()).is_err());
    record.fence_dispatch(4, 9, LATER.into()).unwrap();
    assert_eq!(record.attempt, 2);
}

#[test]
fn first_message_and_paused_queue_validate_content_digests() {
    let mut record = FirstMessageRecord::new("manual-2", "Run tests", NOW).unwrap();
    record.payload_sha256 = "0".repeat(64);
    assert!(record.validate().is_err());

    let mut queued = QueuedAgentMessage::new(1, "Review output".into(), NOW.into()).unwrap();
    queued.content.push('!');
    assert!(queued.validate().is_err());
}

#[test]
fn agent_operation_takeover_fences_the_stale_holder_and_keeps_effect_identity() {
    let mut agent = super::tests::agent();
    let initial = ActiveOpLease::successor(
        None,
        "start-operation".into(),
        MajorOpKind::StartAgent,
        "worker-a".into(),
        0,
    )
    .unwrap();
    agent.hydrate_operation_lease(Some(initial.clone()));
    assert_eq!(agent.operation_fence(), initial.op_fence);
    assert!(
        initial
            .take_over("worker-a".into(), initial.lease_until_ms)
            .is_none()
    );
    assert!(
        initial
            .reacquire_expired(initial.lease_until_ms - 1)
            .is_none()
    );

    let next = initial
        .take_over("worker-b".into(), initial.lease_until_ms)
        .unwrap();
    agent.hydrate_operation_lease(Some(next.clone()));
    assert_eq!(agent.operation_lease(), Some(&next));
    assert_ne!(agent.operation_lease(), Some(&initial));
    assert!(next.op_fence > initial.op_fence);
    assert_eq!(next.originating_fence(), initial.op_fence);
    assert_eq!(
        next.effect_keys(agent.id.as_str()),
        initial.effect_keys(agent.id.as_str())
    );
    agent.work.settle(LATER.into());
    assert!(agent.operation_lease().is_none());
    assert_eq!(agent.operation_fence(), next.op_fence);
}

#[test]
fn rollback_custody_remains_unsettled_after_lease_expiry() {
    let mut agent = super::tests::agent();
    let mut lease = ActiveOpLease::successor(
        None,
        "stop-operation".into(),
        MajorOpKind::StopAgent,
        "stop-worker".into(),
        0,
    )
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    agent.hydrate_operation_lease(Some(lease.clone()));
    assert!(!agent.work.is_settled());
    assert!(lease.renew(lease.lease_until_ms).is_none());
    assert_eq!(agent.operation_lease(), Some(&lease));
    let next = lease
        .take_over("successor".into(), lease.lease_until_ms)
        .unwrap();
    assert_eq!(next.phase, OpExecPhase::FencingRollback);
    assert_eq!(next.deadline_at_ms, lease.deadline_at_ms);
}

#[test]
fn agent_start_and_controls_renew_under_their_admitted_deadline() {
    for (kind, deadline) in [
        (MajorOpKind::StartAgent, 60_000),
        (MajorOpKind::StopAgent, 45_000),
        (MajorOpKind::RestartAgent, 45_000),
        (MajorOpKind::DeleteAgent, 45_000),
    ] {
        let initial =
            ActiveOpLease::successor(None, "agent-operation".into(), kind, "worker".into(), 0)
                .unwrap();
        assert_eq!(initial.lease_until_ms, 5_000);
        assert_eq!(initial.deadline_at_ms, deadline);
        assert!(initial.reacquire_expired(4_999).is_none());
        let renewed = initial.renew(4_999).unwrap();
        assert_eq!(renewed.lease_until_ms, 9_999);
        assert_eq!(renewed.op_fence, initial.op_fence);
        assert_eq!(renewed.deadline_at_ms, deadline);
        let next = initial.reacquire_expired(5_000).unwrap();
        assert!(next.op_fence > initial.op_fence);
        assert_eq!(next.deadline_at_ms, deadline);
    }
}
