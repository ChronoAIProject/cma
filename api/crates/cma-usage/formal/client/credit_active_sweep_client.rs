use cma_usage::credit_active_sweep::*;
use vstd::prelude::*;

verus! {

pub fn owner_poll_binds_the_present_worker(worker: u32) {
    let guarded = credit_owner_poll_mode(Some(worker));
    assert(guarded matches CreditOwnerPoll::Drain(actual) && actual == worker);
    let refresh = credit_owner_poll_mode::<u32>(None);
    assert(refresh is Refresh); // checks credit_owner_poll_mode_rule as active_credit_owner_poll_mode with credit_active_sweep::owner_poll_binds_the_present_worker in credit_active_sweep::active_poll_keeps_worker_and_cursor
}

pub fn owner_poll_resumes_or_restarts(cursor: String) {
    let ghost original = cursor@;
    let next = credit_owner_poll_next(Some(cursor));
    assert(next matches CreditOwnerPage::Resume(actual) && actual@ == original);
    let restart = credit_owner_poll_next(None);
    assert(restart matches CreditOwnerPage::Restart { delay_seconds } && delay_seconds == 30); // checks credit_owner_poll_next_rule as active_credit_owner_poll_next with credit_active_sweep::owner_poll_resumes_or_restarts in credit_active_sweep::active_poll_keeps_worker_and_cursor
}

pub fn sweep_needs_fresh_standing() {
    let present = credit_sweep_fresh(Some(&7u32));
    assert(present);
    let missing = credit_sweep_fresh::<u32>(None);
    assert(!missing); // checks credit_sweep_fresh_rule as active_credit_sweep_fresh with credit_active_sweep::sweep_needs_fresh_standing in credit_active_sweep::only_unconfirmed_progress_stops_a_fresh_sweep
}

pub fn sweep_stops_when_standing_is_unconfirmed() {
    let proceed = credit_sweep_progress(CreditPauseProgress::PendingDrain);
    assert(proceed);
    let stop = credit_sweep_progress(CreditPauseProgress::StandingUnconfirmed);
    assert(!stop); // checks credit_sweep_progress_rule as active_credit_sweep_progress with credit_active_sweep::sweep_stops_when_standing_is_unconfirmed in credit_active_sweep::only_unconfirmed_progress_stops_a_fresh_sweep
}

pub fn target_generation_keeps_the_original_positive_binding(value: u64)
    requires value > 0,
{
    let accepted = credit_target_generation(Some(value));
    assert(accepted == Some(value));
    let zero = credit_target_generation(Some(0));
    assert(zero.is_none()); // checks credit_target_generation_rule as active_credit_target_generation with credit_active_sweep::target_generation_keeps_the_original_positive_binding in credit_active_sweep::full_page_continues_past_every_rejected_target
}

pub fn scan_starts_at_zero() {
    let scan = start_credit_target_scan();
    assert(scanned_count(&scan) == 0); // checks credit_target_scan_start_rule as active_credit_target_start with credit_active_sweep::scan_starts_at_zero in credit_active_sweep::full_page_continues_past_every_rejected_target
    assert(scanned_tail(&scan).is_none());
}

pub fn scan_keeps_the_last_scanned_identity(first: String, last: String) {
    let ghost expected = last@;
    let mut scan = start_credit_target_scan();
    scan.record(first);
    scan.record(last);
    assert(scanned_count(&scan) == 2); // checks credit_target_scan_row_rule as active_credit_target_scan_row with credit_active_sweep::scan_keeps_the_last_scanned_identity in credit_active_sweep::full_page_continues_past_every_rejected_target
    assert(scanned_tail(&scan) matches Some(actual) && actual@ == expected);
}

pub fn full_target_page_resumes_at_its_last_row(id: String) {
    let ghost expected = id@;
    let mut scan = start_credit_target_scan();
    scan.record(id);
    let next = scan.next(1);
    assert(next matches Some(actual) && actual@ == expected); // checks credit_target_next_rule as active_credit_target_next with credit_active_sweep::full_target_page_resumes_at_its_last_row in credit_active_sweep::full_page_continues_past_every_rejected_target
    let empty = start_credit_target_scan().next(1);
    assert(empty.is_none());
}

}
