use cma_core_store::sandbox_transactions::phase_write_rules::{
    abort_awaits_reply, acknowledged_outcome, phase_next, phase_outcome, readback_outcome,
    MeasuredOutcome, PhaseNext, PhaseResult,
};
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
        assert(applied is Commit && committed is Publish && unknown is ReadBack && replayed is Answer && aborted is Retry && again is Retry && failed is Refuse && refused is Refuse); // checks phase_next_rule with phase_write_client::an_unknown_commit_is_never_repeated in phase_write::every_result_has_one_continuation
    }

    pub fn an_end_without_an_answer_is_unconfirmed() {
        let committed = phase_outcome(PhaseResult::Committed);
        let replayed = phase_outcome(PhaseResult::Replayed);
        let refused = phase_outcome(PhaseResult::Refused);
        let aborted = phase_outcome(PhaseResult::StartFailed { transient: true });
        let failed = phase_outcome(PhaseResult::WriteFailed { transient: false });
        let unresolved = phase_outcome(PhaseResult::CommitFailed);
        assert(committed is Committed && replayed is ConfirmedByReadback && refused is Refused && aborted is Aborted && failed is Unconfirmed && unresolved is Unconfirmed); // checks phase_outcome_rule with phase_write_client::an_end_without_an_answer_is_unconfirmed in phase_write::every_result_has_one_continuation
    }

    pub fn only_a_known_answer_waits_for_its_abort() {
        let refused = abort_awaits_reply(MeasuredOutcome::Refused);
        let replayed = abort_awaits_reply(MeasuredOutcome::ConfirmedByReadback);
        let aborted = abort_awaits_reply(MeasuredOutcome::Aborted);
        let unconfirmed = abort_awaits_reply(MeasuredOutcome::Unconfirmed);
        assert(refused && replayed && !aborted && !unconfirmed); // checks abort_awaits_reply_rule with phase_write_client::only_a_known_answer_waits_for_its_abort in phase_write::an_unanswered_abort_keeps_the_answer_and_is_unconfirmed
    }

    pub fn an_unanswered_abort_is_unconfirmed() {
        let answered = acknowledged_outcome(MeasuredOutcome::Refused, true);
        let unanswered = acknowledged_outcome(MeasuredOutcome::Refused, false);
        assert(answered is Refused && unanswered is Unconfirmed); // checks acknowledged_outcome_rule with phase_write_client::an_unanswered_abort_is_unconfirmed in phase_write::an_unanswered_abort_keeps_the_answer_and_is_unconfirmed
    }

    pub fn a_missing_write_is_not_confirmed() {
        let found = readback_outcome(true);
        let missing = readback_outcome(false);
        assert(found is ConfirmedByReadback && missing is Unconfirmed); // checks readback_outcome_rule with phase_write_client::a_missing_write_is_not_confirmed in phase_write::a_readback_is_measured_by_its_result
    }
}
