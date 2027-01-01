use cma_operation_runner::agent_ownership::coordinator_reconciliation::{
    reconciliation_deferral, reconciliation_is_observed, reconciliation_page_plan,
    reconciliation_read_page, reconciliation_skips_allow_observation, ReconciliationDeferral,
    ReconciliationPage,
};

verus! {

pub fn check_reconciliation_page_plan<Page>(
    ready: bool, candidates_empty: Option<bool>, supplied: Option<Page>,
) {
    let unavailable = reconciliation_page_plan(false, None, Some(5u8));
    let empty = reconciliation_page_plan(true, Some(true), Some(5u8));
    let exact = reconciliation_page_plan(true, Some(false), Some(5u8));
    assert(unavailable is Skip && empty is Skip && exact == ReconciliationPage::UseSupplied(5u8)); // checks reconciliation_page_plan_result with check_reconciliation_page_plan in coordinator_reconciliation::reconciliation_page_preserves_empty_success_and_skips_unavailable_reads
    let ghost original = supplied;
    let result = reconciliation_page_plan(ready, candidates_empty, supplied);
    assert(result matches ReconciliationPage::UseSupplied(page) ==>
        ready && candidates_empty == Some(false) && original == Some(page));
}

pub fn check_reconciliation_read_page<Page, Error>(reply: Option<Result<Page, Error>>) {
    let failed = reconciliation_read_page::<u8, u8>(Some(Err(3)));
    let timeout = reconciliation_read_page::<u8, u8>(None);
    let exact = reconciliation_read_page(Some(Ok::<u8, u8>(0)));
    assert(failed is None && timeout is None && exact == Some(0u8)); // checks reconciliation_read_page_result with check_reconciliation_read_page in coordinator_reconciliation::reconciliation_page_preserves_empty_success_and_skips_unavailable_reads
    let ghost original = reply;
    let result = reconciliation_read_page(reply);
    assert(result matches Some(page) ==> original == Some(Ok(page)));
}

pub fn check_reconciliation_deferral<Deadline>(
    deadline: Option<Deadline>, span: Option<i128>, ready: Option<bool>, has_slot: Option<bool>,
) {
    let expired = reconciliation_deferral(Some(7u8), Some(0), Some(true), Some(false));
    let current = reconciliation_deferral(Some(7u8), Some(1), Some(true), Some(false));
    let held = reconciliation_deferral(Some(7u8), Some(1), Some(true), Some(true));
    assert(expired is Skip && current == ReconciliationDeferral::DeferUntil(7u8) && held is Skip); // checks reconciliation_deferral_result with check_reconciliation_deferral in coordinator_reconciliation::reconciliation_deferral_requires_current_readiness_and_no_tracked_slot
    let ghost original = deadline;
    let result = reconciliation_deferral(deadline, span, ready, has_slot);
    assert(result matches ReconciliationDeferral::DeferUntil(until) ==>
        original == Some(until) && ready == Some(true) && has_slot == Some(false));
}

pub fn check_reconciliation_skips() {
    let skipped = reconciliation_skips_allow_observation(1);
    assert(!skipped); // checks reconciliation_skips_result with check_reconciliation_skips in coordinator_reconciliation::reconciliation_requires_a_current_membership_tick
    let current = reconciliation_skips_allow_observation(0);
    assert(current);
}

pub fn check_reconciliation_observation() {
    let current = reconciliation_is_observed(true, 0);
    let ended = reconciliation_is_observed(false, 0);
    let skipped = reconciliation_is_observed(true, 1);
    assert(current && !ended && !skipped); // checks reconciliation_observed_result with check_reconciliation_observation in coordinator_reconciliation::only_a_serving_member_without_a_skip_observes
}

}
