use cma_usage::admission_count_rules::*;
use vstd::prelude::*;

verus! {

pub fn advisory_count_bound_keeps_the_minimum_without_clamping_readback() {
    let minimum = admission_count_bound(0);
    let configured = admission_count_bound(7);
    assert(minimum == 1 && configured == 7); // checks admission_count_bound_rule as admission_count_bound with admission_count_client::advisory_count_bound_keeps_the_minimum_without_clamping_readback in admission_capacity_boundary::advisory_counts_preserve_bound_saturation_and_pending_reservations
}

pub fn advisory_count_reports_the_actual_observation_and_saturates_at_equality() {
    let below = admission_capacity_count(6, 7);
    let exact = admission_capacity_count(7, 7);
    let beyond = admission_capacity_count(9, 7);
    assert(below.observed == 6 && below.bound == 7 && !below.saturated // checks admission_capacity_count_rule as admission_capacity_count with admission_count_client::advisory_count_reports_the_actual_observation_and_saturates_at_equality in admission_capacity_boundary::advisory_counts_preserve_bound_saturation_and_pending_reservations
        && exact.observed == 7 && exact.saturated && beyond.observed == 9 && beyond.saturated);
}

pub fn missing_registration_is_zero_and_a_full_counter_stays_bounded() {
    let missing = admission_registration_count(None, 7);
    let full = admission_registration_count(Some(9), 7);
    assert(missing.observed == 0 && missing.bound == 7 && !missing.saturated // checks admission_registration_count_rule as admission_registration_count with admission_count_client::missing_registration_is_zero_and_a_full_counter_stays_bounded in admission_capacity_boundary::advisory_counts_preserve_bound_saturation_and_pending_reservations
        && full.observed == 7 && full.saturated);
}

pub fn pending_reservations_are_counted_before_the_effective_limit() {
    let partial = admission_retained_count(3, 2, 7);
    let full = admission_retained_count(3, 4, 7);
    let overflow = admission_retained_count(u64::MAX, 5, 7);
    assert(partial.observed == 5 && !partial.saturated && full.observed == 7 && full.saturated // checks admission_retained_count_rule as admission_retained_count with admission_count_client::pending_reservations_are_counted_before_the_effective_limit in admission_capacity_boundary::advisory_counts_preserve_bound_saturation_and_pending_reservations
        && overflow.observed == 7 && overflow.saturated);
}

pub fn pending_fence_precedes_the_census_and_each_configured_count() {
    let empty = admission_read_plan(false, None, None, None);
    let without_home_ceiling = admission_read_plan(true, None, None, Some(4));
    let all = admission_read_plan(true, Some(2), Some(3), Some(4));
    assert(empty@[0] is PendingFence && empty@[1] is Skip // checks admission_read_plan_rule as admission_read_plan with admission_count_client::pending_fence_precedes_the_census_and_each_configured_count in admission_capacity_boundary::advisory_read_plan_preserves_the_pending_fence_and_query_order
        && empty@[2] is Skip && empty@[3] is Skip && empty@[4] is Skip
        && without_home_ceiling@[0] is PendingFence && without_home_ceiling@[1] is PendingCensus
        && without_home_ceiling@[3] is Skip
        && (without_home_ceiling@[4] matches CapacityRead::ActiveSessions(limit) && limit == 4)
        && (all@[2] matches CapacityRead::Registrations(limit) && limit == 2)
        && (all@[3] matches CapacityRead::RetainedHomes(limit) && limit == 3));
}

}
