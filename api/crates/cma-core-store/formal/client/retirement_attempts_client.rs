use cma_core_store::sandbox_transactions::retirement_attempts::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {
    pub fn sixteen_attempts_and_the_first_does_not_wait(late: usize)
        requires late >= 16,
    {
        let first = retirement_attempt(0, RetirementTransactionStart::Runner);
        let last = retirement_attempt(15, RetirementTransactionStart::CallerScope);
        let ended = retirement_attempt(late, RetirementTransactionStart::Runner);
        assert(first == (RetirementAttempt::Run { pause: false, begin: true }) && last == (RetirementAttempt::Run { pause: true, begin: false }) && ended is Stop); // checks retirement_attempt_rule with retirement_attempts_client::sixteen_attempts_and_the_first_does_not_wait in retirement_attempts::a_retirement_has_sixteen_attempts
    }

    pub fn the_short_pauses_come_first(seed: u64) {
        let first = retirement_pause(1, 1_999);
        let fifth = retirement_pause(5, seed);
        let sixth = retirement_pause(6, seed);
        let ghost bounded = fifth matches RetirementPause::Micros(micros) && 5_000 <= micros < 10_000;
        assert(first == RetirementPause::Micros(1_499) && bounded && sixth == RetirementPause::Contention(3)); // checks retirement_pause_rule with retirement_attempts_client::the_short_pauses_come_first in retirement_attempts::the_pauses_keep_their_original_windows
    }

    pub fn one_known_reason_is_enough(transient: bool, outbox: bool, claim: bool) {
        let none = retirement_body_retries(false, false, false);
        let any = retirement_body_retries(transient, outbox, claim);
        assert(!none && (transient || outbox || claim ==> any)); // checks retirement_body_retries_rule with retirement_attempts_client::one_known_reason_is_enough in retirement_attempts::only_known_reasons_repeat_a_body
    }

    pub fn a_failure_is_repeated_only_after_the_abort_call(attempt: usize)
        requires attempt < 15,
    {
        let again = retirement_failure_step(RetirementFailure::Driver { error: 1u8, retryable: true, aborted: Ok(()) }, attempt);
        let abort_error = retirement_failure_step(RetirementFailure::Driver { error: 1u8, retryable: true, aborted: Err(2u8) }, attempt);
        let last = retirement_failure_step(RetirementFailure::Driver { error: 1u8, retryable: true, aborted: Ok(()) }, 15);
        let other = retirement_failure_step(RetirementFailure::Driver { error: 1u8, retryable: false, aborted: Err(2u8) }, attempt);
        let start = retirement_failure_step(RetirementFailure::Start(3u8), attempt);
        let domain = retirement_failure_step(RetirementFailure::Domain(4u8), attempt);
        let ghost refused = abort_error == RetirementFailureStep::Refused(2u8) && last == RetirementFailureStep::Refused(1u8)
            && other == last && start == RetirementFailureStep::Refused(3u8) && domain == RetirementFailureStep::Refused(4u8);
        assert(again is Again && refused); // checks retirement_failure_step_rule with retirement_attempts_client::a_failure_is_repeated_only_after_the_abort_call in retirement_attempts::a_failed_body_is_repeated_only_after_the_abort_call
    }

    pub fn an_unknown_commit_needs_its_confirmation(sealed: u64) {
        let committed = retirement_commit_step(CommitResolution::<u8>::Committed, sealed);
        let retried = retirement_commit_step(CommitResolution::Retry(5u8), sealed);
        let unknown = retirement_commit_step(CommitResolution::Unknown(6u8), sealed);
        let failed = retirement_commit_step(CommitResolution::Failed(7u8), sealed);
        assert(committed == RetirementCommit::<u64, u8>::Sealed(sealed) && retried is Again && unknown == RetirementCommit::Confirm(sealed, 6u8) && failed == RetirementCommit::<u64, u8>::Unavailable(7u8)); // checks retirement_commit_step_rule with retirement_attempts_client::an_unknown_commit_needs_its_confirmation in retirement_attempts::only_a_confirmed_commit_seals
    }

    pub fn a_missing_record_confirms_nothing(sealed: u64) {
        let confirmed = retirement_confirmation(Ok::<_, u8>(Some(sealed)), 1u8);
        let missing = retirement_confirmation(Ok::<Option<u64>, u8>(None), 1u8);
        let failed = retirement_confirmation(Err::<Option<u64>, u8>(2u8), 1u8);
        assert(confirmed == Ok::<u64, u8>(sealed) && missing == Err::<u64, u8>(1) && failed == Err::<u64, u8>(2)); // checks retirement_confirmation_rule with retirement_attempts_client::a_missing_record_confirms_nothing in retirement_attempts::an_unknown_commit_needs_its_durable_record
    }
}
