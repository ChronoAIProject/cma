use cma_core_store::sandbox_transactions::phase_write_rules::{
    abort_awaits_reply, acknowledged_outcome, phase_next, phase_outcome, readback_outcome,
    write_result, MeasuredOutcome, PhaseNext, PhaseResult,
};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_core_store::sandbox_transactions::phase_write_rules::write_result_rule;
use vstd::prelude::*;

verus! {
    pub fn an_unknown_commit_is_never_repeated() {
        let applied = phase_next(PhaseResult::Applied);
        let committed = phase_next(PhaseResult::Committed);
        let unknown = phase_next(PhaseResult::CommitUnknown);
        let replayed = phase_next(PhaseResult::Replayed);
        let aborted = phase_next(PhaseResult::CommitAborted);
        let again = phase_next(PhaseResult::WriteFailed { transient: true });
        let failed = phase_next(PhaseResult::StartFailed { transient: false });
        let refused = phase_next(PhaseResult::CommitFailed);
        assert(applied is Commit && committed is Publish && unknown is ReadBack && replayed is Answer && aborted is Retry && again is Retry && failed is Refuse && refused is Refuse); // checks phase_next_rule with phase_write_client::an_unknown_commit_is_never_repeated in sandbox_claim_rules::an_unknown_commit_is_never_repeated
    }

    pub fn an_end_without_an_answer_is_unconfirmed() {
        let committed = phase_outcome(PhaseResult::Committed);
        let replayed = phase_outcome(PhaseResult::Replayed);
        let refused = phase_outcome(PhaseResult::Refused);
        let aborted = phase_outcome(PhaseResult::StartFailed { transient: true });
        let failed = phase_outcome(PhaseResult::WriteFailed { transient: false });
        let unresolved = phase_outcome(PhaseResult::CommitFailed);
        assert(committed is Committed && replayed is ConfirmedByReadback && refused is Refused && aborted is Aborted && failed is Unconfirmed && unresolved is Unconfirmed); // checks phase_outcome_rule with phase_write_client::an_end_without_an_answer_is_unconfirmed in sandbox_claim_rules::an_end_without_an_answer_is_unconfirmed
    }

    pub fn only_a_known_answer_waits_for_its_abort() {
        let refused = abort_awaits_reply(MeasuredOutcome::Refused);
        let replayed = abort_awaits_reply(MeasuredOutcome::ConfirmedByReadback);
        let aborted = abort_awaits_reply(MeasuredOutcome::Aborted);
        let unconfirmed = abort_awaits_reply(MeasuredOutcome::Unconfirmed);
        assert(refused && replayed && !aborted && !unconfirmed); // checks abort_awaits_reply_rule with phase_write_client::only_a_known_answer_waits_for_its_abort in sandbox_claim_rules::only_a_known_answer_waits_for_its_abort
    }

    pub fn an_unanswered_abort_is_unconfirmed() {
        let answered = acknowledged_outcome(MeasuredOutcome::Refused, true);
        let unanswered = acknowledged_outcome(MeasuredOutcome::Refused, false);
        assert(answered is Refused && unanswered is Unconfirmed); // checks acknowledged_outcome_rule with phase_write_client::an_unanswered_abort_is_unconfirmed in sandbox_claim_rules::an_unanswered_abort_is_unconfirmed
    }

    pub fn a_missing_write_is_not_confirmed() {
        let found = readback_outcome(true);
        let missing = readback_outcome(false);
        assert(found is ConfirmedByReadback && missing is Unconfirmed); // checks readback_outcome_rule with phase_write_client::a_missing_write_is_not_confirmed in sandbox_claim_rules::a_missing_write_is_not_confirmed
    }

    pub fn only_the_driver_can_be_transient(value: u64, error: u64) {
        let never = |error: u64| -> (again: bool) requires false, { true };
        let again = |error: u64| -> (again: bool) ensures again == (error == 7), { error == 7 };
        let applied = write_result::<u64, u64>(Ok(&Confirmed::Applied(value)), never);
        let replayed = write_result::<u64, u64>(Ok(&Confirmed::Replayed(value)), never);
        let stale = write_result::<u64, u64>(Ok(&Confirmed::StaleFence), never);
        let superseded = write_result::<u64, u64>(Ok(&Confirmed::Superseded), never);
        let driver = write_result::<u64, u64>(Err(Some(error)), again);
        let refused = write_result::<u64, u64>(Err(None), never);
        let ghost exact = applied is Applied && replayed is Replayed && stale is Refused && superseded is Refused
            && driver == (PhaseResult::WriteFailed { transient: error == 7 }) && refused == (PhaseResult::WriteFailed { transient: false });
        assert(exact); // checks write_result_rule with phase_write_client::only_the_driver_can_be_transient in sandbox_claim_rules::only_the_driver_can_be_transient
    }

    proof fn write_result_has_one_answer<T, D, F: FnOnce(D) -> bool>(
        written: Result<&Confirmed<T>, Option<D>>, transient: F,
        one: PhaseResult, other: PhaseResult,
    )
        requires
            written is Err && written->Err_0 is Some ==> cma_core_store::rules::answers_one_result_to(transient, written->Err_0->0),
            write_result_rule(written, transient, one),
            write_result_rule(written, transient, other),
        ensures
            one == other,
    {
    }
}
