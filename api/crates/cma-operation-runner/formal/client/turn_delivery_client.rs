use cma_operation_runner::fenced_timeout::turn_delivery_rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_turn_writer() {
    let funded = turn_send_plan(TurnInputKind::RefreshContext, true, true, true, true);
    let context = turn_send_plan(TurnInputKind::RefreshContext, false, true, true, false);
    let settings = turn_send_plan(TurnInputKind::Configure, false, true, true, true);
    let command = turn_send_plan(TurnInputKind::Other, false, true, true, true);
    let trigger = turn_send_plan(TurnInputKind::Other, false, false, true, false);
    let direct = turn_send_plan(TurnInputKind::Other, false, false, false, false);
    let ghost exact = funded.writer is Funded && funded.remember_writer
        && context.writer is ManagedContext && !context.remember_writer
        && settings.writer is Settings && settings.remember_writer
        && command.writer is Command && !command.remember_writer
        && trigger.writer is Trigger && direct.writer is Direct;
    assert(exact); // checks turn_send_plan_result with turn_delivery_client::check_turn_writer in fenced_timeout::turn_delivery::writer_priority_preserves_the_single_guarded_send
}

pub fn check_turn_classification() {
    let confirmed = turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::Confirmed);
    let refusal = turn_classify_send(TurnInputKind::Configure, TurnRuntimeWrite::Unsupported);
    let cancel = turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::Unsupported);
    let deferred = turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::AuthorityUnavailable);
    let missing = turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::NotWritten);
    let unclear = turn_classify_send(TurnInputKind::Other, TurnRuntimeWrite::Ambiguous);
    let ghost exact = confirmed is Confirmed && refusal is Rejected && cancel is PreWrite
        && deferred is SourceDeferred && missing is PreWrite && unclear is Ambiguous;
    assert(exact); // checks turn_send_result_kind with turn_delivery_client::check_turn_classification in fenced_timeout::turn_delivery::runtime_result_keeps_refusal_deferred_and_ambiguity_distinct
}

pub fn check_turn_delivery(original_detail: &str) {
    let row = TurnDeliveryRecord {
        sequence: 5, state: TurnDeliveryState::Observed, failure: None, input: TurnInputKind::Other,
    };
    let stale = turn_delivery_step(6, Some(row), TurnSendResult::Confirmed);
    let retained = turn_delivery_step(5, Some(row), TurnSendResult::Ambiguous);
    let unknown = TurnDeliveryRecord { state: TurnDeliveryState::RecoveryRequired, ..row };
    let refusal = turn_delivery_step(5, Some(unknown), TurnSendResult::PreWrite);
    let recovered = turn_delivery_step(5, Some(unknown), TurnSendResult::Confirmed);
    let prewrite = turn_delivery_step(5, Some(TurnDeliveryRecord { state: TurnDeliveryState::PreWriteFailed, ..row }), TurnSendResult::Confirmed);
    let retained_ambiguity = turn_delivery_step(5, Some(TurnDeliveryRecord {
        failure: Some(original_detail), ..unknown
    }), TurnSendResult::PreWrite);
    let retained_refusal = turn_delivery_step(5, Some(TurnDeliveryRecord {
        state: TurnDeliveryState::PreWriteFailed, failure: Some(original_detail), ..row
    }), TurnSendResult::Confirmed);
    let fresh = TurnDeliveryRecord { state: TurnDeliveryState::Fenced, ..row };
    let deferred = turn_delivery_step(5, Some(fresh), TurnSendResult::SourceDeferred);
    let context = turn_delivery_step(5, Some(TurnDeliveryRecord { input: TurnInputKind::RefreshContext, ..fresh }), TurnSendResult::Confirmed);
    let lost = turn_delivery_step(5, None, TurnSendResult::Confirmed);
    let retired = TurnDeliveryRecord { state: TurnDeliveryState::RuntimeLost, ..fresh };
    let retired_write = turn_delivery_step(5, Some(retired), TurnSendResult::Confirmed);
    let retired_recovery = turn_delivery_step(5, Some(retired), TurnSendResult::Ambiguous);
    let ghost exact = stale is FenceReplaced && lost is FenceReplaced
        && (retired_write matches TurnDeliveryStep::RefuseTransition { write, refusal }
            && write is ConfirmWrite && refusal is Write)
        && (retired_recovery matches TurnDeliveryStep::RefuseTransition { write, refusal }
            && write is RequireRecovery && refusal is State)
        && retained is RetainedReceipt && (refusal matches TurnDeliveryStep::RetainedAmbiguity(None))
        && (prewrite matches TurnDeliveryStep::RetainedPreWrite(None))
        && (retained_ambiguity matches TurnDeliveryStep::RetainedAmbiguity(Some(detail)) && detail == original_detail)
        && (retained_refusal matches TurnDeliveryStep::RetainedPreWrite(Some(detail)) && detail == original_detail)
        && (recovered matches TurnDeliveryStep::Publish(p) && p.operation is ConfirmWrite && p.queued is Deliver && p.rollback is Skip)
        && (deferred matches TurnDeliveryStep::Publish(p) && p.operation is FailBeforeWrite && p.queued is Retry && p.rollback is DeferredSource)
        && (context matches TurnDeliveryStep::Publish(p) && p.operation is ObserveExecution && p.update_context);
    assert(exact); // checks turn_delivery_step_result with turn_delivery_client::check_turn_delivery in fenced_timeout::turn_delivery::retained_outcome_precedes_the_new_writer_result
}

pub fn check_turn_delivery_transition() {
    let confirmed = turn_delivery_transition(TurnDeliveryState::RuntimeLost, TurnDeliveryWrite::ConfirmWrite);
    let observed = turn_delivery_transition(TurnDeliveryState::RuntimeLost, TurnDeliveryWrite::ObserveExecution);
    let prewrite = turn_delivery_transition(TurnDeliveryState::RuntimeLost, TurnDeliveryWrite::FailBeforeWrite);
    let ambiguous = turn_delivery_transition(TurnDeliveryState::RuntimeLost, TurnDeliveryWrite::RequireRecovery);
    let revived = turn_delivery_transition(TurnDeliveryState::RecoveryRequired, TurnDeliveryWrite::ConfirmWrite);
    let execution = turn_delivery_transition(TurnDeliveryState::Confirmed, TurnDeliveryWrite::ObserveExecution);
    let ghost exact = execution.is_ok() && confirmed == Err(TurnDeliveryRefusal::Write)
        && observed == Err(TurnDeliveryRefusal::Execution) && prewrite == Err(TurnDeliveryRefusal::State)
        && ambiguous == Err(TurnDeliveryRefusal::State) && revived.is_ok();
    assert(exact); // checks turn_delivery_transition_result with turn_delivery_client::check_turn_delivery_transition in fenced_timeout::turn_delivery::runtime_lost_cannot_publish_a_late_delivery
}

pub fn check_turn_queued() {
    let rows = [
        TurnQueuedRecord { sequence: 4, state: TurnQueuedState::Other },
        TurnQueuedRecord { sequence: 8, state: TurnQueuedState::RecoveryRequired },
        TurnQueuedRecord { sequence: 8, state: TurnQueuedState::Fenced },
    ];
    let missing = turn_queued_delivery(Some(10), &rows, TurnQueuedWrite::Deliver);
    let absent = turn_queued_delivery(None, &rows, TurnQueuedWrite::Deliver);
    let confirmed = turn_queued_delivery(Some(8), &rows, TurnQueuedWrite::Deliver);
    let uncertain = turn_queued_delivery(Some(8), &rows, TurnQueuedWrite::Recover);
    let refused = turn_queued_delivery(Some(8), &rows, TurnQueuedWrite::Retry);
    let ghost exact = missing is Missing && absent is Unbound && (confirmed matches TurnQueuedDelivery::Apply(1))
        && uncertain is FenceReplaced && refused is FenceReplaced;
    assert(exact); // checks turn_queued_delivery_result with turn_delivery_client::check_turn_queued in fenced_timeout::turn_delivery::first_queued_fence_wins_and_recovery_is_confirmed_only
}

pub fn check_turn_finish() {
    let ok = turn_delivery_finish(TurnDeliveryCommit::Stored, TurnSendResult::Confirmed);
    let retry = turn_delivery_finish(TurnDeliveryCommit::Conflict, TurnSendResult::Confirmed);
    let fail = turn_delivery_finish(TurnDeliveryCommit::Failed, TurnSendResult::Confirmed);
    let ambiguous = turn_delivery_finish(TurnDeliveryCommit::Stored, TurnSendResult::Ambiguous);
    let rejected = turn_delivery_finish(TurnDeliveryCommit::Stored, TurnSendResult::Rejected);
    let deferred = turn_delivery_finish(TurnDeliveryCommit::Stored, TurnSendResult::SourceDeferred);
    let ghost exact = ok is Receipt && retry is Reread && fail is Failed
        && ambiguous is Ambiguous && rejected is InvalidRequest && deferred is RuntimeUnavailable;
    assert(exact); // checks turn_delivery_finish_result with turn_delivery_client::check_turn_finish in fenced_timeout::turn_delivery::only_commit_conflict_rereads_without_sending
}

pub fn check_turn_interrupt_resume(status: AgentStatus) {
    let resume = turn_interrupt_resumes(status);
    let wait = turn_interrupt_resumes(AgentStatus::WaitingApproval);
    let running = turn_interrupt_resumes(AgentStatus::Working);
    let ghost exact = (resume <==> status is WaitingApproval) && wait && !running;
    assert(exact); // checks turn_interrupt_resumes_result with turn_delivery_client::check_turn_interrupt_resume in fenced_timeout::turn_delivery::interrupt_resume_keeps_the_original_approval_state
}

pub fn check_turn_frame() {
    let overflow = turn_commit_frame(u64::MAX, u64::MAX, u64::MAX, Some(1));
    let logs = turn_commit_frame(10, 10, u64::MAX, Some(1));
    let missing = turn_commit_frame(10, 10, 2, None);
    let unchanged = turn_commit_frame(10, 10, 2, Some(3));
    let advanced = turn_commit_frame(10, 11, 2, Some(3));
    let ghost exact = (overflow matches Err(TurnFrameRefusal::RevisionOverflow))
        && (logs matches Err(TurnFrameRefusal::LogOverflow)) && (missing matches Err(TurnFrameRefusal::LogOverflow))
        && (unchanged matches Ok(frame) && frame.revision_update == Some(11) && frame.last_sequence == 5)
        && (advanced matches Ok(frame) && frame.revision_update is None && frame.last_sequence == 5);
    assert(exact); // checks turn_commit_frame_result with turn_delivery_client::check_turn_frame in fenced_timeout::turn_delivery::commit_preserves_revision_and_log_overflow_priority
}

pub fn check_turn_candidate() {
    let corrupt = turn_commit_candidate(Err::<(), u64>(9), None);
    let no_generation = turn_commit_candidate(Ok::<(), u64>(()), None);
    let valid = turn_commit_candidate(Ok::<(), u64>(()), Some(7));
    let ghost exact = (corrupt matches Err(TurnCandidateRefusal::InvalidConversation(9)))
        && (no_generation matches Err(TurnCandidateRefusal::MissingGeneration)) && valid == Ok::<u64, TurnCandidateRefusal<u64>>(7);
    assert(exact); // checks turn_commit_candidate_result with turn_delivery_client::check_turn_candidate in fenced_timeout::turn_delivery::validation_precedes_missing_generation
}

} // verus!
