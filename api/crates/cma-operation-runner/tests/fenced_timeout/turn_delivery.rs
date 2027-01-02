use cma_operation_runner::fenced_timeout::turn_delivery_rules::*;
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn writer_priority_preserves_the_single_guarded_send() {
    use TurnInputKind::*;
    use TurnWriter::*;
    for (kind, funded, command, trigger, reconnect, writer, remember_writer) in [
        (RefreshContext, true, true, true, true, Funded, true),
        (
            RefreshContext,
            false,
            true,
            true,
            false,
            ManagedContext,
            false,
        ),
        (Configure, false, true, true, true, Settings, true),
        (Other, false, true, true, true, Command, false),
        (Other, false, false, true, false, Trigger, false),
        (Other, false, false, false, false, Direct, false),
    ] {
        assert_eq!(
            turn_send_plan(kind, funded, command, trigger, reconnect),
            TurnSendPlan {
                writer,
                remember_writer
            }
        );
    }
}

#[test]
fn runtime_result_keeps_refusal_deferred_and_ambiguity_distinct() {
    assert_eq!(
        turn_classify_send(TurnInputKind::Configure, TurnRuntimeWrite::Unsupported),
        TurnSendResult::Rejected
    );
    assert_eq!(
        turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::Unsupported),
        TurnSendResult::PreWrite
    );
    assert_eq!(
        turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::AuthorityUnavailable),
        TurnSendResult::SourceDeferred
    );
    assert_eq!(
        turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::NotWritten),
        TurnSendResult::PreWrite
    );
    assert_eq!(
        turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::Ambiguous),
        TurnSendResult::Ambiguous
    );
    assert_eq!(
        turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::Confirmed),
        TurnSendResult::Confirmed
    );
}

#[test]
fn retained_outcome_precedes_the_new_writer_result() {
    let row = TurnDeliveryRecord {
        sequence: 5,
        state: TurnDeliveryState::Observed,
        failure: Some("old detail"),
        input: TurnInputKind::Other,
    };
    assert_eq!(
        turn_delivery_step(6, Some(row), TurnSendResult::Confirmed),
        TurnDeliveryStep::FenceReplaced
    );
    assert_eq!(
        turn_delivery_step(5, None, TurnSendResult::Confirmed),
        TurnDeliveryStep::FenceReplaced
    );
    assert_eq!(
        turn_delivery_step(5, Some(row), TurnSendResult::Ambiguous),
        TurnDeliveryStep::RetainedReceipt
    );
    let pending = TurnDeliveryRecord {
        state: TurnDeliveryState::RecoveryRequired,
        ..row
    };
    assert_eq!(
        turn_delivery_step(5, Some(pending), TurnSendResult::PreWrite),
        TurnDeliveryStep::RetainedAmbiguity(Some("old detail"))
    );
    assert_eq!(
        turn_delivery_step(5, Some(pending), TurnSendResult::Confirmed),
        TurnDeliveryStep::Publish(TurnDeliveryPublication {
            operation: TurnDeliveryWrite::ConfirmWrite,
            queued: TurnQueuedWrite::Deliver,
            rollback: TurnPreWriteRollback::Skip,
            update_context: false,
        })
    );
    let failed = TurnDeliveryRecord {
        state: TurnDeliveryState::PreWriteFailed,
        ..row
    };
    assert_eq!(
        turn_delivery_step(5, Some(failed), TurnSendResult::Confirmed),
        TurnDeliveryStep::RetainedPreWrite(Some("old detail"))
    );
    let fresh = TurnDeliveryRecord {
        state: TurnDeliveryState::Fenced,
        ..row
    };
    assert_eq!(
        turn_delivery_step(5, Some(fresh), TurnSendResult::SourceDeferred),
        TurnDeliveryStep::Publish(TurnDeliveryPublication {
            operation: TurnDeliveryWrite::FailBeforeWrite,
            queued: TurnQueuedWrite::Retry,
            rollback: TurnPreWriteRollback::DeferredSource,
            update_context: false,
        })
    );
    let refresh = TurnDeliveryRecord {
        input: TurnInputKind::RefreshContext,
        ..fresh
    };
    assert_eq!(
        turn_delivery_step(5, Some(refresh), TurnSendResult::Confirmed),
        TurnDeliveryStep::Publish(TurnDeliveryPublication {
            operation: TurnDeliveryWrite::ObserveExecution,
            queued: TurnQueuedWrite::Deliver,
            rollback: TurnPreWriteRollback::Skip,
            update_context: true,
        })
    );
}

#[test]
fn runtime_lost_cannot_publish_a_late_delivery() {
    let lost = TurnDeliveryRecord {
        sequence: 5,
        state: TurnDeliveryState::RuntimeLost,
        failure: Some("runtime lost before confirmation"),
        input: TurnInputKind::Other,
    };
    for (input, send, write, refusal) in [
        (
            TurnInputKind::Other,
            TurnSendResult::Confirmed,
            TurnDeliveryWrite::ConfirmWrite,
            TurnDeliveryRefusal::Write,
        ),
        (
            TurnInputKind::RefreshContext,
            TurnSendResult::Confirmed,
            TurnDeliveryWrite::ObserveExecution,
            TurnDeliveryRefusal::Execution,
        ),
        (
            TurnInputKind::Other,
            TurnSendResult::PreWrite,
            TurnDeliveryWrite::FailBeforeWrite,
            TurnDeliveryRefusal::State,
        ),
        (
            TurnInputKind::Other,
            TurnSendResult::Ambiguous,
            TurnDeliveryWrite::RequireRecovery,
            TurnDeliveryRefusal::State,
        ),
    ] {
        assert_eq!(
            turn_delivery_step(5, Some(TurnDeliveryRecord { input, ..lost }), send),
            TurnDeliveryStep::RefuseTransition { write, refusal },
        );
        assert_eq!(turn_delivery_transition(lost.state, write), Err(refusal));
    }
    assert_eq!(
        turn_delivery_transition(
            TurnDeliveryState::RecoveryRequired,
            TurnDeliveryWrite::ConfirmWrite
        ),
        Ok(()),
    );
    assert_eq!(
        turn_delivery_step(6, Some(lost), TurnSendResult::Confirmed),
        TurnDeliveryStep::FenceReplaced,
    );
}

#[test]
fn first_queued_fence_wins_and_recovery_is_confirmed_only() {
    let rows = [
        TurnQueuedRecord {
            sequence: 4,
            state: TurnQueuedState::Other,
        },
        TurnQueuedRecord {
            sequence: 8,
            state: TurnQueuedState::RecoveryRequired,
        },
        TurnQueuedRecord {
            sequence: 8,
            state: TurnQueuedState::Fenced,
        },
    ];
    assert_eq!(
        turn_queued_delivery(None, &rows, TurnQueuedWrite::Deliver),
        TurnQueuedDelivery::Unbound
    );
    assert_eq!(
        turn_queued_delivery(Some(10), &rows, TurnQueuedWrite::Deliver),
        TurnQueuedDelivery::Missing
    );
    assert_eq!(
        turn_queued_delivery(Some(8), &rows, TurnQueuedWrite::Deliver),
        TurnQueuedDelivery::Apply(1)
    );
    assert_eq!(
        turn_queued_delivery(Some(8), &rows, TurnQueuedWrite::Recover),
        TurnQueuedDelivery::FenceReplaced
    );
    assert_eq!(
        turn_queued_delivery(Some(8), &rows, TurnQueuedWrite::Retry),
        TurnQueuedDelivery::FenceReplaced
    );
}

#[test]
fn only_commit_conflict_rereads_without_sending() {
    use TurnDeliveryCommit::*;
    use TurnSendResult::*;
    assert_eq!(
        turn_delivery_finish(Stored, Confirmed),
        TurnDeliveryFinish::Receipt
    );
    assert_eq!(
        turn_delivery_finish(Conflict, Confirmed),
        TurnDeliveryFinish::Reread
    );
    assert_eq!(
        turn_delivery_finish(Failed, Confirmed),
        TurnDeliveryFinish::Failed
    );
    assert_eq!(
        turn_delivery_finish(Stored, Rejected),
        TurnDeliveryFinish::InvalidRequest
    );
    assert_eq!(
        turn_delivery_finish(Stored, SourceDeferred),
        TurnDeliveryFinish::RuntimeUnavailable
    );
    assert_eq!(
        turn_delivery_finish(Stored, Ambiguous),
        TurnDeliveryFinish::Ambiguous
    );
}

#[test]
fn interrupt_resume_keeps_the_original_approval_state() {
    assert!(turn_interrupt_resumes(AgentStatus::WaitingApproval));
    assert!(!turn_interrupt_resumes(AgentStatus::Working));
    assert!(!turn_interrupt_resumes(AgentStatus::Ready));
}

#[test]
fn commit_preserves_revision_and_log_overflow_priority() {
    assert_eq!(
        turn_commit_frame(u64::MAX, u64::MAX, u64::MAX, Some(1)),
        Err(TurnFrameRefusal::RevisionOverflow)
    );
    assert_eq!(
        turn_commit_frame(10, 10, u64::MAX, Some(1)),
        Err(TurnFrameRefusal::LogOverflow)
    );
    assert_eq!(
        turn_commit_frame(10, 10, 2, None),
        Err(TurnFrameRefusal::LogOverflow)
    );
    assert_eq!(
        turn_commit_frame(10, 10, 2, Some(3)),
        Ok(TurnCommitFrame {
            revision_update: Some(11),
            last_sequence: 5
        })
    );
    assert_eq!(
        turn_commit_frame(10, 11, 2, Some(3)),
        Ok(TurnCommitFrame {
            revision_update: None,
            last_sequence: 5
        })
    );
}

#[test]
fn validation_precedes_missing_generation() {
    assert_eq!(
        turn_commit_candidate(Err::<(), _>(9), None),
        Err(TurnCandidateRefusal::InvalidConversation(9))
    );
    assert_eq!(
        turn_commit_candidate(Ok::<(), u64>(()), None),
        Err(TurnCandidateRefusal::MissingGeneration)
    );
    assert_eq!(turn_commit_candidate(Ok::<(), u64>(()), Some(7)), Ok(7));
}
