use cma_core_store::conversation_interrupt_timing::rules::*;
use vstd::prelude::*;

verus! {
    fn retry(previous: Stage, next: Stage) {
        let backoff = retry_attempt(Stage::Backoff, Stage::MemberAdmission);
        assert(backoff); // checks interrupt_attempt_rule with conversation_interrupt_timing_client::retry in conversation_interrupt_timing::only_backoff_to_member_admission_counts_an_attempt
        let fresh = retry_attempt(Stage::Adoption, Stage::MemberAdmission);
        assert(!fresh);
        if retry_attempt(previous, next) { assert(previous == Stage::Backoff && next == Stage::MemberAdmission); }
    }

    fn conflict(code: Option<i32>) {
        let conflict = write_conflict(Some(112));
        assert(conflict); // checks interrupt_conflict_code_rule with conversation_interrupt_timing_client::conflict in conversation_interrupt_timing::only_write_conflict_counts_as_contention
        let timeout = write_conflict(Some(50));
        assert(!timeout);
        if write_conflict(code) { assert(code == Some(112i32)); }
    }

    fn aborted_write(transient: bool, code: Option<i32>) {
        let retryable_conflict = reports_aborted_write(true, Some(112));
        let conflict_without_retry = reports_aborted_write(false, Some(112));
        let retryable_timeout = reports_aborted_write(true, Some(50));
        let retry_without_code = reports_aborted_write(true, None);
        assert(retryable_conflict && !conflict_without_retry && !retryable_timeout && !retry_without_code); // checks report_aborted_write_rule with conversation_interrupt_timing_client::aborted_write in conversation_interrupt_timing::only_retryable_write_conflict_is_reported_as_aborted
        if reports_aborted_write(transient, code) {
            assert(transient && code == Some(112i32));
        }
    }

    fn emission(committed: bool, millis: u128) {
        let slow = record(true, 100);
        assert(slow == Record::Committed); // checks interrupt_record_rule with conversation_interrupt_timing_client::emission in conversation_interrupt_timing::fast_success_is_silent_and_failures_are_recorded
        let fast = record(true, 99);
        assert(fast == Record::Skip);
        let cancelled = record(false, 0);
        assert(cancelled == Record::Uncommitted);
        if let Record::Skip = record(committed, millis) { assert(committed && millis < 100); }
    }

    fn admission(claim: Option<u64>, fenced_interrupt: bool) {
        let fenced = write_admission(Some(7u64), true);
        assert(fenced.0@ == "agent_interrupt"@); // checks interrupt_admission_rule with conversation_interrupt_timing_client::admission in conversation_interrupt_timing::only_a_claimed_first_interrupt_fence_selects_interrupt_admission
        assert(fenced.1 == Some(7));
        let waiting = write_admission(Some(7u64), false);
        assert(waiting.0@ == "agent_conversation"@ && waiting.1.is_none());
        let plan = write_admission(claim, fenced_interrupt);
        assert(plan.1.is_some() == (claim.is_some() && fenced_interrupt));
        if plan.1.is_some() {
            assert(plan.1 == claim && plan.0@ == "agent_interrupt"@);
        } else {
            assert(plan.0@ == "agent_conversation"@);
        }
    }
}
