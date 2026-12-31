use cma_core_store::admission_retry::rules::{admission_start, admission_step, admission_wake, AdmissionStep};
use vstd::prelude::*;

verus! {
    pub fn an_admission_starts_with_five_seconds() {
        let start = admission_start();
        assert(start.attempt == 0 && start.budget_millis == 5_000); // checks admission_start_rule with admission_retry_client::an_admission_starts_with_five_seconds in admission_retry::a_new_admission_has_five_seconds_and_no_attempt
    }

    pub fn a_retry_waits_inside_its_budget(attempt: u32, seed: u64, remaining: u128)
        requires attempt > 0
    {
        let first = admission_step(0, seed, 0);
        let ended = admission_step(attempt, seed, 0);
        let short = admission_step(attempt, seed, 7);
        let long = admission_step(attempt, seed, 5_000_000_000);
        assert(first == AdmissionStep::First { attempt: 1 } && ended == AdmissionStep::Stop && short == AdmissionStep::Wait { nanos: 7 } && (long matches AdmissionStep::Wait { nanos } && 5_000_000 <= nanos <= 111_000_000)); // checks admission_step_rule with admission_retry_client::a_retry_waits_inside_its_budget in admission_retry::a_retry_waits_for_its_delay_but_never_past_the_deadline
        let any = admission_step(attempt, seed, remaining);
        assert(any matches AdmissionStep::Wait { nanos } ==> 0 < nanos <= remaining);
    }

    pub fn a_finished_wait_counts_and_checks_the_deadline() {
        let open = admission_wake(4, 1);
        let late = admission_wake(4, 0);
        let last = admission_wake(u32::MAX, 1);
        assert(open.attempt == 5 && open.open && late.attempt == 5 && !late.open && last.attempt == u32::MAX && last.open); // checks admission_wake_rule with admission_retry_client::a_finished_wait_counts_and_checks_the_deadline in admission_retry::a_finished_wait_counts_one_attempt_and_checks_the_deadline
    }
}
