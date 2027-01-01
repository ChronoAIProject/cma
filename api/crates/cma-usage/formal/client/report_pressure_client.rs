use cma_usage::report_pressure_rules::*;
use vstd::prelude::*;

verus! {

pub fn pressure_resets_after_one_second_and_reports_failure_first() {
    let equal = report_checkout_pressure(2, Some(1_000_000_000), 250_000_001, 2_000_000_000, false);
    let expired = report_checkout_pressure(2, Some(1_000_000_001), 250_000_001, 2_000_000_000, false);
    let fast = report_checkout_pressure(2, Some(0), 250_000_000, 2_000_000_000, false);
    let failed = report_checkout_pressure(2, Some(0), 2_000_000_001, 2_000_000_000, true);
    let hard = report_checkout_pressure(2, Some(0), 2_000_000_001, 2_000_000_000, false);
    assert(equal.streak == 3 && (equal.cause matches Some(ReportPressureCause::SustainedSlowCheckout)) // checks report_checkout_pressure_rule as report_checkout_pressure with report_pressure_client::pressure_resets_after_one_second_and_reports_failure_first in pool_pressure_boundary::checkout_streak_and_deadline_keep_original_priority
        && expired.streak == 1 && expired.cause.is_none() && fast.streak == 0 && !fast.keep_sample
        && (failed.cause matches Some(ReportPressureCause::CheckoutFailed))
        && (hard.cause matches Some(ReportPressureCause::CheckoutDeadline)));
}

pub fn checkout_tracking_uses_the_exact_original_map_ceiling() {
    let before_lock = report_track_checkout(false, None);
    let safe = report_track_checkout(false, Some(31));
    let full = report_track_checkout(false, Some(32));
    let failed = report_track_checkout(true, None);
    assert(before_lock is ReadCount && safe is Insert && full is Skip && failed is Skip); // checks report_track_checkout_rule as report_track_checkout with report_pressure_client::checkout_tracking_uses_the_exact_original_map_ceiling in pool_pressure_boundary::returned_connections_use_the_real_map_bound_and_hold_deadline
}

pub fn hold_deadline_is_strict_and_missing_samples_never_open() {
    let exact = report_hold_pressure(Some(6_000_000_000), 6_000_000_000);
    let past = report_hold_pressure(Some(6_000_000_001), 6_000_000_000);
    let missing = report_hold_pressure(None, 6_000_000_000);
    assert(!exact && past && !missing); // checks report_hold_pressure_rule as report_hold_pressure with report_pressure_client::hold_deadline_is_strict_and_missing_samples_never_open in pool_pressure_boundary::returned_connections_use_the_real_map_bound_and_hold_deadline
}

pub fn reporting_circuit_recovers_at_the_stored_timestamp() {
    let before = report_pressure_refuses(30, 29);
    let exact = report_pressure_refuses(30, 30);
    assert(before && !exact); // checks report_pressure_refuses_rule as report_pressure_refuses with report_pressure_client::reporting_circuit_recovers_at_the_stored_timestamp in pool_pressure_boundary::only_the_rejected_task_marks_pressure_and_recovers_at_the_cutoff
}

pub fn next_circuit_deadline_is_exactly_thirty_seconds_later() {
    let next = report_circuit_deadline(10);
    let last = report_circuit_deadline(u64::MAX - 30);
    let overflowed = report_circuit_deadline(u64::MAX - 29);
    assert(next == Some(40) && last == Some(u64::MAX) && overflowed.is_none()); // checks report_circuit_deadline_rule as report_circuit_deadline with report_pressure_client::next_circuit_deadline_is_exactly_thirty_seconds_later in pool_pressure_boundary::publication_keeps_the_later_atomic_deadline_and_reports_the_exact_horizon
}

pub fn reporting_circuit_publication_keeps_a_concurrent_later_deadline() {
    let later = report_circuit_publication(71, 70);
    let extended = report_circuit_publication(69, 70);
    let equal = report_circuit_publication(70, 70);
    assert(later == 71 && extended == 70 && equal == 70); // checks report_circuit_publication_rule as report_circuit_publication with report_pressure_client::reporting_circuit_publication_keeps_a_concurrent_later_deadline in pool_pressure_boundary::publication_keeps_the_later_atomic_deadline_and_reports_the_exact_horizon
}

}
