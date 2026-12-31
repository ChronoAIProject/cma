use cma_sandbox_domain::work_retry::{work_retry_nanos, WorkRetryClass, WorkRetryFailure};

verus! {

pub fn check_retry_failure_label(failure: WorkRetryFailure) {
    let waiting = WorkRetryFailure::Waiting.label();
    assert(waiting@ == "waiting"@); // checks retry_failure_label with check_retry_failure_label in work_retry_cases::retry_failure_labels_and_budgets_are_stable
    let label = failure.label();
    assert((failure is Transient) == (label@ == "transient"@));
    assert((failure is ExternalAction) == (label@ == "external_action"@));
}

pub fn check_retry_failure_budget(failure: WorkRetryFailure) {
    let external_budget = WorkRetryFailure::ExternalAction.retry_budget();
    let budget = failure.retry_budget();
    let ghost exact = external_budget == 3 && (if failure is ExternalAction { budget == 3 } else { budget == 12 });
    assert(exact); // checks retry_failure_budget with check_retry_failure_budget in work_retry_cases::retry_failure_labels_and_budgets_are_stable
}

pub fn check_work_retry_nanos(class: WorkRetryClass, budget: u32, attempts: u32, base: u128) {
    let parked = work_retry_nanos(WorkRetryClass::Maintenance, 3, 3, 30_000_000_001);
    assert(parked == (1_800_000_000_000u128, true)); // checks work_retry_nanos_result with check_work_retry_nanos in work_retry_cases::external_action_has_a_small_budget_without_becoming_terminal
    let retry = work_retry_nanos(WorkRetryClass::Maintenance, 3, 2, 30_000_000_001);
    assert(retry == (120_000_000_004u128, false));
    let interactive = work_retry_nanos(WorkRetryClass::Interactive, 3, u32::MAX, 30_000_000_001);
    assert(interactive == (300_000_000_000u128, false));
    let (delay, parked) = work_retry_nanos(class, budget, attempts, base);
    assert(parked <==> class is Maintenance && attempts >= budget);
    assert(delay >= base);
    assert(!parked && base <= 300_000_000_000 ==> delay <= 300_000_000_000);
    assert(!parked && (class is Interactive && attempts <= 2 || attempts == 0) ==> delay == base);
}

}
