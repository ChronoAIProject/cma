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

    fn emission(committed: bool, millis: u128) {
        let slow = record(true, 100);
        assert(slow == Record::Committed); // checks interrupt_record_rule with conversation_interrupt_timing_client::emission in conversation_interrupt_timing::fast_success_is_silent_and_failures_are_recorded
        let fast = record(true, 99);
        assert(fast == Record::Skip);
        let cancelled = record(false, 0);
        assert(cancelled == Record::Uncommitted);
        if let Record::Skip = record(committed, millis) { assert(committed && millis < 100); }
    }
}
