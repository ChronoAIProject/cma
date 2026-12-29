use cma_usage::*;
use vstd::prelude::*;

verus! {

pub fn check_bounded_add() {
    let actual = bounded_add(u64::MAX, 1, u64::MAX);
    assert(actual.is_none()); // checks bounded_add_rule as bounded_add with check_bounded_add in usage_compatibility::billed_interval_preserves_quantity_and_stored_shape
    let other = bounded_add(5, 7, 12);
    assert(other == Some(12));
}

pub fn check_spend_total() {
    let actual = spend_total(1, 2, 3, 4);
    assert(actual == Some(10)); // checks spend_total_rule as spend_total with check_spend_total in commitment_uses_every_source_and_signed_storage_limit
    let other = spend_total(9_223_372_036_854_775_807, 0, 0, 1);
    assert(other.is_none());
}

pub fn check_period() {
    let actual = period(Some(7), Some(7));
    assert(actual.is_none()); // checks period_rule as period with check_period in usage_compatibility::period_limits_rounding_and_spend_stop_preserve_exact_values
    let other = period(Some(7), Some(8));
    assert(other == Some((7, 8)));
}

pub fn check_adopt_period() {
    let actual = adopt_period(7, 9, 7, 10, true);
    assert(actual.is_none()); // checks adopt_period_rule as adopt_period with check_adopt_period in period_revision_preserves_open_liabilities
    let other = adopt_period(7, 9, 7, 10, false);
    assert(other == Some(10));
}

pub fn check_spend_levels() {
    let actual = spend_levels(101, 80, 90, 4, 3);
    assert(actual == Some((80, 90, 83))); // checks spend_levels_rule as spend_levels with check_spend_levels in usage_compatibility::period_limits_rounding_and_spend_stop_preserve_exact_values
    let other = spend_levels(100, 80, 90, 90, 0);
    assert(other.is_none());
}

pub fn check_report_window() {
    let actual = report_window(1, 2_592_001, 2_592_001);
    assert(actual); // checks report_window_rule as report_window with check_report_window in usage_compatibility::reports_bound_half_open_ranges_and_unaligned_chart_points
    let other = report_window(1, 2_592_002, 2_592_002);
    assert(!other);
}

pub fn check_round_half_even() {
    proof { vstd::arithmetic::power2::lemma2_to64(); }
    let actual = round_half_even(125, 1);
    assert(actual == Some(62)); // checks round_half_even_rule as round_half_even with check_round_half_even in measured_quantities_round_binary_half_ties_to_even
    let other = round_half_even(375, 1);
    assert(other == Some(188));
}

pub fn check_cloud_commitment() {
    let actual = cloud_commitment(60, 0, 60, 81, 1);
    assert(actual == Some(82)); // checks cloud_commitment_rule as cloud_commitment with check_cloud_commitment in usage_compatibility::period_limits_rounding_and_spend_stop_preserve_exact_values
    let other = cloud_commitment(61, 0, 60, 81, 1);
    assert(other.is_none());
}

pub fn check_spend_gate() {
    let actual = spend_gate(82, 84, 80, 83);
    assert(actual == (true, false, true)); // checks spend_gate_rule as spend_gate with check_spend_gate in usage_compatibility::period_limits_rounding_and_spend_stop_preserve_exact_values
    let other = spend_gate(83, 83, 80, 83);
    assert(other == (true, true, true));
}

pub fn check_spend_refusal() {
    let actual = spend_refusal(true, true, true, false);
    assert(actual == Some(SpendRefusal::Exhausted)); // checks spend_refusal_rule as spend_refusal with check_spend_refusal in spend_refusal_prioritizes_exhaustion_and_metering
    let other = spend_refusal(false, false, false, false);
    assert(other.is_none());
}

pub fn check_byte_budget() {
    let actual = debit_bytes(178, 178);
    assert(actual == Some(0)); // checks byte_budget_rule as debit_bytes with check_byte_budget in projection_budget::bson_projection_budget_counts_encoded_bytes_and_refuses_without_mutation
    let other = debit_bytes(177, 178);
    assert(other.is_none());
}

pub fn check_minute_cursor() {
    let actual = minute_cursor(59, 121, 61);
    assert(!actual); // checks minute_cursor_rule as minute_cursor with check_minute_cursor in usage_compatibility::minute_evidence_preserves_partial_buckets_and_cursor_limit
    let other = minute_cursor(59, 121, 60);
    assert(other);
    let other = minute_cursor(59, 121, 121);
    assert(other);
}

pub fn check_aggregate_window() {
    let actual = aggregate_window(86_400);
    assert(actual); // checks aggregate_window_rule as aggregate_window with check_aggregate_window in aggregate_rejects_chunks_longer_than_one_day
    let beyond = aggregate_window(86_401);
    assert(!beyond);
}

pub fn check_completeness_scope() {
    let actual = completeness_scope(60_000, 60_000, 120_000);
    assert(actual == Ok(120_000)); // checks completeness_scope_rule as completeness_scope with check_completeness_scope in completeness_preserves_minute_scope_and_refusal_priority
    let overflow = completeness_scope(u64::MAX, 60_000, 120_001);
    assert(overflow == Err(CompletenessScopeError::MinuteOverflow));
    let outside = completeness_scope(60_000, 60_000, 120_001);
    assert(outside == Err(CompletenessScopeError::Scope));
}

pub fn check_range_seconds() {
    let result = Range { from: 9, to: 3 }.seconds();
    assert(result == 0); // checks range_seconds_rule as range_seconds with check_range_seconds in usage_compatibility::reports_bound_half_open_ranges_and_unaligned_chart_points
    let duration = Range { from: 1, to: 4 }.seconds();
    assert(duration == 3);
}

pub fn check_range_intersection() {
    let result = Range { from: 10, to: 20 }.intersect(Range { from: 13, to: 22 });
    assert(result.from == 13 && result.to == 20); // checks range_intersection_rule as range_intersection with check_range_intersection in usage_compatibility::reports_bound_half_open_ranges_and_unaligned_chart_points
}

pub fn check_allocated_usage() {
    let result = Allocation { running: true, cpu_millis: 250, memory_mib: 512, disk_gib: 8 }.usage(60);
    assert(result == Ok(UsageTotals { uptime_seconds: 60, cpu_millis_seconds: 15_000, memory_mib_seconds: 30_720, disk_gib_seconds: 480 })); // checks allocated_usage_rule as allocated_usage with check_allocated_usage in usage_compatibility::billed_interval_preserves_quantity_and_stored_shape
}

pub fn check_totals_add() {
    let left = UsageTotals { uptime_seconds: 1, cpu_millis_seconds: 2, memory_mib_seconds: 4, disk_gib_seconds: 8 };
    let right = UsageTotals { uptime_seconds: 10, cpu_millis_seconds: 20, memory_mib_seconds: 40, disk_gib_seconds: 80 };
    let result = left.checked_add(&right);
    assert(result == Ok(UsageTotals { uptime_seconds: 11, cpu_millis_seconds: 22, memory_mib_seconds: 44, disk_gib_seconds: 88 })); // checks totals_add_rule as totals_add with check_totals_add in usage_compatibility::billed_interval_preserves_quantity_and_stored_shape
}

pub fn check_billing_epoch() {
    let actual = cma_usage::billing_authority::BillingEpoch::try_from(-1);
    assert(actual == Err(cma_usage::billing_authority::AuthorityError::Malformed)); // checks billing_authority::billing_epoch_rule as billing_epoch with check_billing_epoch in billing_authority_preserves_zero_legacy_and_rejects_other_authority
}

pub fn check_legacy_authority() {
    use cma_usage::billing_authority::{AuthorityError, AuthorityObservation, BillingEpoch, BillingMode};
    let absent = AuthorityObservation::Absent.require_legacy_compatible();
    assert(absent == Ok(()));
    let possible = BillingEpoch::try_from(0);
    assert(possible.is_ok());
    let external = AuthorityObservation::Retained { epoch: possible.unwrap(), mode: BillingMode::External };
    let refused = external.require_legacy_compatible();
    assert(refused == Err(AuthorityError::UnsupportedExecution)); // checks billing_authority::legacy_authority_rule as legacy_authority with check_legacy_authority in billing_authority_preserves_zero_legacy_and_rejects_other_authority
}

pub fn check_predecessor() {
    let actual = has_expected_predecessor(2, false);
    assert(!actual); // checks predecessor_rule as predecessor with check_predecessor in completeness_refuses_a_missing_predecessor_after_the_first_revision
    let first = has_expected_predecessor(1, false);
    assert(first);
}

pub fn check_retained_home_limit() {
    let actual = retained_home_limit(Some(12), 0);
    assert(actual == Some(12)); // checks retained_home_limit_rule as retained_home_limit with check_retained_home_limit in retained_home_limit_uses_zero_only_as_absent_deployment_cap
}

pub fn check_deployment_admits() {
    use cma_usage::deployment_capacity::{DeploymentCapacity, ReservedCapacity};
    let available = DeploymentCapacity { cpu_millis: 4_000, memory_mib: 8_192 };
    let reserved = ReservedCapacity { resources: 1, cpu_millis: 3_000, memory_mib: 2_048 };
    let actual = available.admits(reserved, RequestedCapacity { cpu_millis: 1_000, memory_mib: 6_145 });
    assert(!actual); // checks deployment_capacity::admits_rule as deployment_admits with check_deployment_admits in deployment_capacity_keeps_limits_and_saturates_stored_totals
}

pub fn check_available_capacity() {
    use cma_usage::deployment_capacity::{AvailableCapacity, DeploymentCapacity, ReservedCapacity};
    let available = DeploymentCapacity { cpu_millis: 4_000, memory_mib: 8_192 };
    let reserved = ReservedCapacity { resources: 1, cpu_millis: 4_001, memory_mib: 2_048 };
    let actual = available.available_after(reserved);
    assert(actual == AvailableCapacity { cpu_millis: 0, memory_mib: 6_144 }); // checks deployment_capacity::available_rule as available_capacity with check_available_capacity in deployment_capacity_keeps_limits_and_saturates_stored_totals
}

pub fn check_include_capacity() {
    use cma_usage::deployment_capacity::ReservedCapacity;
    let mut actual = ReservedCapacity { resources: 3, cpu_millis: u64::MAX, memory_mib: 3 };
    actual.include(RequestedCapacity { cpu_millis: 1_000, memory_mib: 10 });
    assert(actual == ReservedCapacity { resources: 4, cpu_millis: u64::MAX, memory_mib: 13 }); // checks deployment_capacity::include_rule as include_capacity with check_include_capacity in deployment_capacity_keeps_limits_and_saturates_stored_totals
}

}
