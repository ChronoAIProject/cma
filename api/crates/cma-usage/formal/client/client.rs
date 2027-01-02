mod legacy_write;
mod completeness_outcomes;
mod parent_amounts;
mod daily_budget;
mod allocation_midnight;
mod allocation_bucket_publication_client;
mod allocation_bucket_coverage_client;
mod allocation_revision_chain;
mod completeness_delivery_client;
mod completeness_prefix_client;
mod aggregate_rules;
mod checkpoint_sweep_client;
mod minute_checkpoint;
#[path = "credit_active_sweep_client.rs"]
mod credit_active_sweep;
mod credit_storage_336;
mod quantize;
mod projection;
mod projection_batch;
mod lifecycle;
mod query_validation;
mod statement_validation;
mod measured_claims_client;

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
    let actual = cma_platform::rules::period(Some(7), Some(7));
    assert(actual.is_none());
    let other = cma_platform::rules::period(Some(7), Some(8));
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
    assert(actual == Some((80, 90, 83)));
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
    let external_mode = AuthorityObservation::Retained { epoch: possible.unwrap(), mode: BillingMode::External };
    let refused = external_mode.require_legacy_compatible();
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

fn example_policy() -> (policy: cma_usage::budget::BudgetPolicy)
    ensures
        policy.input_token_units == 2,
        policy.output_token_units == 3,
        policy.max_unobserved_units == 4,
        policy.turn_limit == 30,
        policy.usage_timeout_seconds == 10,
{
    cma_usage::budget::BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 30,
        max_calls_per_turn: 1,
        day_timezone: "UTC".to_string(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 4,
        usage_timeout_seconds: 10,
    }
}

pub fn check_value_usage() {
    let policy = example_policy();
    let actual = policy.value_usage(2, 3);
    assert(actual == Ok(13));
}

pub fn check_turn_headroom() {
    let policy = example_policy();
    let actual = policy.require_turn_headroom(26);
    assert(actual == Err(cma_usage::budget::BudgetError::TurnExhausted));
}

pub fn check_new_turn() {
    let reservation = cma_usage::budget::TurnReservation::new(example_policy(), 100);
    assert(reservation.reserved_units == 30 && !reservation.final_usage_known); // checks budget::ledger::new_turn_rule as new_turn with check_new_turn in turn_accounting_preserves_rates_liability_and_stop_order
}

pub fn check_settlement_debit() {
    let reservation = cma_usage::budget::TurnReservation::new(example_policy(), 100);
    let actual = reservation.settlement_debit();
    assert(actual == 30); // checks budget::ledger::settlement_debit_rule as settlement_debit with check_settlement_debit in turn_accounting_preserves_rates_liability_and_stop_order
}

pub fn check_turn_observe() {
    let mut reservation = cma_usage::budget::TurnReservation::new(example_policy(), 100);
    let declined = reservation.observe(13, 0, 99);
    assert(declined == Err(cma_usage::budget::BudgetError::Unavailable));
    let actual = reservation.observe(13, 0, 100);
    assert(actual == Ok(()) && reservation.observed == 26 && reservation.stop == Some(cma_usage::budget::BudgetError::TurnExhausted)); // checks budget::ledger::observe_rule as turn_observe with check_turn_observe in turn_accounting_preserves_rates_liability_and_stop_order
}

pub fn check_turn_stop_reason() {
    let reservation = cma_usage::budget::TurnReservation::new(example_policy(), 100);
    let actual = reservation.stop_reason(110);
    assert(actual.is_none()); // checks budget::ledger::stop_reason_rule as turn_stop_reason with check_turn_stop_reason in turn_accounting_preserves_rates_liability_and_stop_order
}

pub fn check_cloud_policy() {
    let cloud = cma_usage::budget::CloudSpendPolicy { run_rate_units_per_day: 1, max_observation_age_seconds: 0 };
    let actual = cloud.validate();
    assert(actual == Err(cma_usage::budget::BudgetError::InvalidPolicy));
}

pub fn check_platform_levels() {
    use cma_usage::budget::{PlatformBudgetPolicy, SpendLevels};
    let policy = PlatformBudgetPolicy {
        period_cap: 101, period_start: String::new(), period_end: String::new(),
        warning_percent: 80, stop_percent: 90, protected_reserve: 4,
        lag_allowance: 3, cloud: None,
    };
    let actual = policy.levels();
    assert(actual == Ok(SpendLevels { warning: 80, stop: 90, disposable: 83 }));
}

fn sample_period() -> (ledger: cma_usage::budget::PlatformPeriodLedger)
    ensures
        ledger.period_start == 10, ledger.period_end == 100,
        ledger.spent == 5, ledger.reserved == 3, ledger.adjustments == 1,
        ledger.cloud == Some(cma_usage::budget::CloudObservation {
            observed_through: 20, units: 4, recorded_at: 22, settings_revision: 1,
        }),
        ledger.closures@.len() == 0,
{
    use cma_usage::budget::{CloudObservation, PlatformPeriodLedger};
    PlatformPeriodLedger {
        period_start: 10, period_end: 100, settings_revision: 1, spent: 5,
        reserved: 3, adjustments: 1, cloud: Some(CloudObservation {
            observed_through: 20, units: 4, recorded_at: 22, settings_revision: 1,
        }),
        closures: Vec::new(), evaluated_at: 30, revision: 1,
    }
}

fn sample_cloud_policy() -> (policy: cma_usage::budget::PlatformBudgetPolicy)
    ensures policy.cloud == Some(cma_usage::budget::CloudSpendPolicy {
        run_rate_units_per_day: 1, max_observation_age_seconds: 10,
    }),
{
    use cma_usage::budget::{CloudSpendPolicy, PlatformBudgetPolicy};
    PlatformBudgetPolicy {
        period_cap: 101, period_start: String::new(), period_end: String::new(),
        warning_percent: 80, stop_percent: 90, protected_reserve: 4, lag_allowance: 3,
        cloud: Some(CloudSpendPolicy { run_rate_units_per_day: 1, max_observation_age_seconds: 10 }),
    }
}

pub fn check_cloud_committed() {
    let ledger = sample_period();
    let policy = sample_cloud_policy();
    let actual = ledger.cloud_committed(&policy, 30);
    assert(actual == Ok(5)); // checks budget::period::cloud_committed_rule as cloud_committed with check_cloud_committed in period_accounting_preserves_cloud_binding_and_liability
}

pub fn check_period_committed() {
    let ledger = sample_period();
    let policy = sample_cloud_policy();
    assert(cma_usage::budget::projected_cloud(&policy, &ledger, 30) == Some(5));
    let actual = ledger.committed(&policy, 30);
    assert(actual == Ok(14)); // checks budget::period::committed_rule as period_committed with check_period_committed in period_accounting_preserves_cloud_binding_and_liability
}

pub fn check_period_settle() {
    let mut ledger = sample_period();
    let actual = ledger.settle(2, 4);
    assert(actual == Ok(()) && ledger.reserved == 1 && ledger.spent == 9 && ledger.adjustments == 1); // checks budget::period::settled_rule as period_settle with check_period_settle in period_accounting_preserves_cloud_binding_and_liability
}

pub fn check_period_release() {
    let mut ledger = sample_period();
    let actual = ledger.release(4);
    assert(actual == Err(cma_usage::budget::BudgetError::Unavailable) && ledger.reserved == 3); // checks budget::period::released_rule as period_release with check_period_release in period_accounting_preserves_cloud_binding_and_liability
}

pub fn check_period_retain() {
    let mut ledger = sample_period();
    let actual = ledger.retain(2);
    assert(actual == Ok(()) && ledger.reserved == 5 && ledger.spent == 5); // checks budget::period::retained_rule as period_retain with check_period_retain in period_accounting_preserves_cloud_binding_and_liability
}

pub fn check_observed_allocation() {
    let home = HomeObservation { has_receipt: true, released: true, capacity_gib: 8 };
    let actual = observed_allocation(false, true, 250, 512, Some(home));
    assert(actual.running && actual.cpu_millis == 250 && actual.memory_mib == 512 && actual.disk_gib == 0); // checks observed_allocation_rule as observed_allocation with check_observed_allocation in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_usage_within() {
    let meters = Allocation { running: true, cpu_millis: 250, memory_mib: 512, disk_gib: 8 };
    let actual = usage_within(&meters, Range { from: 10, to: 20 }, Range { from: 16, to: 15 });
    assert(actual == Err(UsageError::InvalidTime)); // checks usage_within_rule as usage_within with check_usage_within in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_effective_home_limit() {
    use cma_usage::admission::{AdmissionCeilings, ExistingReserve};
    let ceilings = AdmissionCeilings {
        registrations: Some(3), retained_homes: Some(12), active_sessions: Some(4),
        owner_active_sessions: Some(5),
        existing_reserve: ExistingReserve { retained_homes: Some(1), active_sessions: Some(2) },
    };
    let actual = ceilings.effective_retained_homes(0);
    assert(actual == Some(12)); // checks admission::effective_home_limit_rule as effective_home_limit with check_effective_home_limit in retained_home_limit_uses_zero_only_as_absent_deployment_cap
}

pub fn check_capacity_bounds() {
    use cma_usage::capacity_bounds::{CapacityBounds, CapacityDimension, OutOfBounds};
    let bounds = CapacityBounds { min_cpu_millis: 250, max_cpu_millis: 4_000, min_memory_mib: 512, max_memory_mib: 8_192 };
    let actual = bounds.check(RequestedCapacity { cpu_millis: 249, memory_mib: 511 });
    assert(actual == Err(OutOfBounds { dimension: CapacityDimension::CpuMillis, requested: 249, minimum: 250, maximum: 4_000 })); // checks capacity_bounds::capacity_check_rule as capacity_check with check_capacity_bounds in capacity_bounds_refuse_cpu_before_memory
}

pub fn check_count_limit() {
    use cma_usage::limits::CountLimit;
    let actual = CountLimit(Some(3)).admits(2, 1);
    assert(actual); // checks limits::count_admits_rule as count_admits with check_count_limit in capacity_bounds_refuse_cpu_before_memory
}

pub fn check_platform_values() {
    use cma_usage::budget::{validate_platform_values, BudgetError, PlatformBudgetPolicy};
    let policy = PlatformBudgetPolicy {
        period_cap: 101, period_start: String::new(), period_end: String::new(),
        warning_percent: 90, stop_percent: 90, protected_reserve: 4, lag_allowance: 3, cloud: None,
    };
    let actual = validate_platform_values(&policy);
    assert(actual == Err(BudgetError::InvalidPolicy));
}

pub fn check_tightened_turn() {
    use cma_usage::budget::{tighten_turn_policy, BudgetError};
    let mut current = example_policy();
    let mut incoming = example_policy();
    incoming.max_unobserved_units = 5;
    incoming.turn_limit = 29;
    let actual = tighten_turn_policy(&mut current, &incoming, 24);
    assert(actual == Err(BudgetError::TurnExhausted) && current.turn_limit == 29 && current.max_unobserved_units == 5); // checks budget::ledger::tightened_turn_rule as tightened_turn with check_tightened_turn in turn_accounting_preserves_rates_liability_and_stop_order
}

pub fn check_completeness_uuid() {
    let bad_version = [b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0',
        b'-', b'5', b'0', b'0', b'0', b'-', b'8', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0',
        b'0', b'0', b'0', b'0', b'0', b'2', b'0', b'4'];
    let actual = canonical_v4_uuid(&bad_version);
    assert(!actual); // checks canonical_v4_uuid_rule as completeness_uuid with check_completeness_uuid in completeness_validates_the_canonical_uuid_grammar
}


fn endpoint_policy(start: String, end: String) -> (policy: cma_usage::budget::PlatformBudgetPolicy)
    ensures
        policy.period_start == start,
        policy.period_end == end,
        policy.cloud == Some(cma_usage::budget::CloudSpendPolicy {
            run_rate_units_per_day: 1, max_observation_age_seconds: 100,
        }),
        policy.period_cap == 101 && policy.warning_percent == 80 && policy.stop_percent == 90,
        policy.protected_reserve == 4 && policy.lag_allowance == 3,
{
    use cma_usage::budget::{CloudSpendPolicy, PlatformBudgetPolicy};
    PlatformBudgetPolicy {
        period_cap: 101, period_start: start, period_end: end,
        warning_percent: 80, stop_percent: 90, protected_reserve: 4, lag_allowance: 3,
        cloud: Some(CloudSpendPolicy { run_rate_units_per_day: 1, max_observation_age_seconds: 100 }),
    }
}

pub fn check_platform_period_bounds(start: String, end: String)
    requires
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(start@), Some(10)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(end@), Some(100)),
{
    let policy = endpoint_policy(start, end);
    assert(cma_usage::budget::ordered_timestamps(&policy, 10, 100));
    let actual = policy.period_bounds();
    assert(actual == Ok((10, 100)));
}

pub fn check_valid_platform_policy() {
    use cma_usage::budget::BudgetError;
    let mut policy = endpoint_policy(String::new(), String::new());
    policy.warning_percent = 90;
    let actual = policy.validate();
    assert(actual == Err(BudgetError::InvalidPolicy));
}

pub fn check_platform_adopt_period(start: String, end: String)
    requires
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(start@), Some(10)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(end@), Some(101)),
{
    use cma_usage::budget::{adopt_period, BudgetError};
    let policy = endpoint_policy(start, end);
    assert(cma_usage::budget::platform_period_bounds_rule(&policy, Ok((10, 101))));
    let mut ledger = sample_period();
    assert(!cma_usage::budget::adoptable_end(&ledger, &policy, 100));
    let actual = adopt_period(&mut ledger, &policy);
    assert(actual == Err(BudgetError::Unavailable) && ledger.period_end == 100); // checks budget::period::adopted_period_rule as platform_adopt_period with check_platform_adopt_period in period_revision_preserves_open_liabilities
}

pub fn check_platform_admissible(start: String, end: String)
    requires
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(start@), Some(10)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(end@), Some(100)),
{
    use cma_usage::budget::{admissible, BudgetError};
    let ledger = sample_period();
    let policy = endpoint_policy(start, end);
    assert(cma_usage::budget::ordered_timestamps(&policy, 10, 100));
    assert(cma_usage::budget::adoptable_end(&ledger, &policy, 100));
    let actual = admissible(&ledger, &policy, 100);
    assert(actual == Err(BudgetError::Unavailable)); // checks budget::period::admissible_rule as platform_admissible with check_platform_admissible in period_accounting_preserves_cloud_binding_and_liability
}

pub fn check_operator_open() {
    let actual = cma_usage::budget::OperatorAdmissionState::Unreadable.is_open();
    assert(!actual); // checks budget::spend::operator_open_rule as operator_open with check_operator_open in spend_refusal_prioritizes_exhaustion_and_metering
}

pub fn check_commitment_refusal() {
    use cma_usage::admission::{AdmissionCause, AdmissionRefusal};
    use cma_usage::budget::{OperatorAdmissionState, PlatformAdmissionState};
    let state = PlatformAdmissionState {
        configured: true, closures: Vec::new(), operator_control: OperatorAdmissionState::Unreadable,
    };
    let actual = state.commitment_refusal_for(AdmissionCause::Fresh);
    assert(actual == Some(AdmissionRefusal::Paused)); // checks budget::spend::commitment_refusal_rule as commitment_refusal with check_commitment_refusal in spend_refusal_prioritizes_exhaustion_and_metering
    let existing = state.commitment_refusal_for(AdmissionCause::Continuation);
    assert(existing.is_none());
}

pub fn check_observed_liability() {
    use cma_usage::budget::{OwnerBudget, TurnReservation};
    let mut owner = OwnerBudget { day: 11, spent: 5, reserved: 40, token_units: Some([2, 3]), day_timezone: None };
    let mut turn = TurnReservation::new(example_policy(), 100);
    turn.observed = 28;
    let actual = owner.retain_observed_liability(&mut turn);
    assert(actual == Ok(()) && owner.reserved == 42 && turn.reserved_units == 32 && owner.spent == 5); // checks budget::ledger::observed_liability_rule as observed_liability with check_observed_liability in owner_liability_retains_exact_overage_and_preserves_state_on_overflow
}

pub fn check_commitment_plan() {
    use cma_usage::budget::{decide_commitment, CommitmentDecision, SpendLevels};
    let levels = SpendLevels { warning: 80, stop: 90, disposable: 83 };
    let actual = decide_commitment(82, 2, levels, true);
    assert(actual == CommitmentDecision::Exhausted { stop: false, warn: false }); // checks budget::period::commitment_decision_rule as commitment_plan with check_commitment_plan in usage_compatibility::period_limits_rounding_and_spend_stop_preserve_exact_values
}

pub fn check_record_cloud() {
    use cma_usage::budget::CloudObservation;
    let mut ledger = sample_period();
    let observation = CloudObservation { observed_through: 20, units: 7, recorded_at: 25, settings_revision: 2 };
    let actual = ledger.record_cloud(observation);
    assert(actual == Ok(()) && ledger.cloud == Some(CloudObservation { observed_through: 20, units: 7, recorded_at: 25, settings_revision: 2, }) && ledger.reserved == 3); // checks budget::period::record_cloud_rule as period_record_cloud with check_record_cloud in period_cloud_recording_preserves_period_and_replaces_equal_observation

}

pub fn check_platform_end(start: String, end: String)
    requires
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(start@), Some(10)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(end@), Some(101)),
{
    use cma_usage::budget::{planned_period_end, BudgetError};
    let policy = endpoint_policy(start, end);
    assert(cma_usage::budget::platform_period_bounds_rule(&policy, Ok((10, 101))));
    let ledger = sample_period();
    assert(!cma_usage::budget::adoptable_end(&ledger, &policy, 100));
    let actual = planned_period_end(&ledger, &policy);
    assert(actual == Err(BudgetError::Unavailable)); // checks budget::period::planned_period_end_rule as platform_period_end with check_platform_end in period_revision_preserves_open_liabilities
}

pub fn check_admission_plan() {
    use cma_usage::budget::{plan_admission, AdmissionPlan, BudgetError, Closure, ClosureReason};
    let policy = endpoint_policy(String::new(), String::new());
    let mut ledger = sample_period();
    ledger.closures.push(Closure {
        reason: ClosureReason::SpendStop, since: 20, settings_revision: 1, committed_at_entry: 90,
    });
    assert(ledger.closures@[0].reason == ClosureReason::SpendStop);
    assert(cma_usage::budget::closure_present(&ledger, ClosureReason::SpendStop, true));
    let plan = plan_admission(&ledger, &policy, 1, 30);
    assert(plan == AdmissionPlan::Refuse { reason: BudgetError::PlatformExhausted, committed: 0, unavailable: false, stop: false, warn: false, }); // checks budget::period::plan_admission_rule as admission_plan with check_admission_plan in platform_admission_preserves_order_and_ledger_on_refusal

}

pub fn check_admit_frame() {
    use cma_usage::budget::{BudgetError, Closure, ClosureReason};
    let policy = endpoint_policy(String::new(), String::new());
    let mut ledger = sample_period();
    ledger.closures.push(Closure {
        reason: ClosureReason::SpendStop, since: 20, settings_revision: 1, committed_at_entry: 90,
    });
    assert(ledger.closures@[0].reason == ClosureReason::SpendStop);
    assert(cma_usage::budget::closure_present(&ledger, ClosureReason::SpendStop, true));
    let result = ledger.reserve_commitment(&policy, 10, 1, 30);
    assert(result.is_err() && (result->Err_0).reason == BudgetError::PlatformExhausted && (result->Err_0).closures@.len() == 0 && ledger.reserved == 3); // checks budget::period::admission_rule as period_admit_frame with check_admit_frame in platform_admission_preserves_order_and_ledger_on_refusal

}

pub fn check_apply_admission() {
    use cma_usage::budget::{apply_admission, ClosureReason};
    let mut ledger = sample_period();
    let entered = apply_admission(&mut ledger, 101, 2, 10, 30, 83, true);
    assert(ledger.period_end == 101 && ledger.reserved == 5 && ledger.spent == 5 && entered@.len() == 1 && entered@[0].reason == ClosureReason::SpendWarning); // checks budget::period::admission_update_rule as admission_update with check_apply_admission in platform_admission_preserves_order_and_ledger_on_refusal

}

pub fn check_admission_refusal() {
    use cma_usage::budget::{admission_refusal, BudgetError, ClosureReason};
    let refusal = admission_refusal(BudgetError::PlatformExhausted, 83, 10, 30, false, true, true);
    assert(refusal.closures@.len() == 2 && refusal.closures@[0].reason == ClosureReason::SpendStop && refusal.closures@[1].reason == ClosureReason::SpendWarning); // checks budget::period::refusal_evidence_rule as admission_refusal_entries with check_admission_refusal in platform_admission_preserves_order_and_ledger_on_refusal

}

pub fn check_period_has_closure() {
    use cma_usage::budget::{contains_closure, Closure, ClosureReason};
    let mut ledger = sample_period();
    ledger.closures.push(Closure {
        reason: ClosureReason::SpendWarning, since: 20, settings_revision: 1, committed_at_entry: 80,
    });
    let actual = contains_closure(&ledger, ClosureReason::SpendStop);
    assert(!actual); // checks budget::period::closure_present as period_closure_presence with check_period_has_closure in platform_admission_preserves_order_and_ledger_on_refusal
}

pub fn check_closure_evidence() {
    use cma_usage::budget::{closure, ClosureReason};
    let actual = closure(ClosureReason::SpendWarning, 30, 10, 83);
    assert(actual.since == 30 && actual.settings_revision == 10 && actual.committed_at_entry == 83); // checks budget::period::closure_evidence_rule as period_closure_evidence with check_closure_evidence in platform_admission_preserves_order_and_ledger_on_refusal
}

pub fn check_unavailable_plan() {
    use cma_usage::budget::{unavailable_plan, AdmissionPlan, BudgetError};
    let actual = unavailable_plan(9, true);
    assert(actual == AdmissionPlan::Refuse { reason: BudgetError::Unavailable, committed: 9, unavailable: true, stop: false, warn: false, }); // checks budget::period::unavailable_plan_rule as period_unavailable_plan with check_unavailable_plan in platform_admission_preserves_order_and_ledger_on_refusal

}

pub fn check_same_closure_reason() {
    use cma_usage::budget::{same_reason, ClosureReason};
    let actual = same_reason(ClosureReason::SpendStop, ClosureReason::SpendWarning);
    assert(!actual); // checks budget::period::same_reason_rule as period_same_closure_reason with check_same_closure_reason in platform_admission_preserves_order_and_ledger_on_refusal
}

pub fn check_owner_day() {
    use cma_usage::budget::{BudgetError, OwnerBudget};
    let zone = String::new();
    let mut owner = OwnerBudget { day: 11, spent: 5, reserved: 40, token_units: Some([2, 3]), day_timezone: None };
    let actual = owner.advance_to_day(&zone, 12);
    assert(actual == Err(BudgetError::Unavailable) && owner.day == 11 && owner.reserved == 40); // checks budget::ledger::advanced_owner_day_rule as owner_advance_day with check_owner_day in owner_day_transition_preserves_open_liability
}

pub fn check_copy_owner() {
    use cma_usage::budget::{copy_owner_budget, OwnerBudget};
    let owner = OwnerBudget { day: 11, spent: 5, reserved: 40, token_units: Some([2, 3]), day_timezone: None };
    let actual = copy_owner_budget(&owner);
    assert(actual == owner && actual.reserved == 40); // checks budget::ledger::copied_owner_rule as owner_copy with check_copy_owner in owner_day_transition_preserves_open_liability
}

pub fn check_owner_hold() {
    use cma_usage::budget::{BudgetError, OwnerBudget};
    let policy = example_policy();
    let mut owner = OwnerBudget { day: 11, spent: 5, reserved: 40, token_units: Some([4, 3]), day_timezone: Some(policy.day_timezone.clone()) };
    let actual = owner.reserve_for_day(&policy, 1, Ok(12));
    assert(actual == Err(BudgetError::Unavailable) && owner.reserved == 40 && owner.day == 11); // checks budget::ledger::owner_hold_rule as owner_reserve_day with check_owner_hold in owner_day_transition_preserves_open_liability
}

pub fn check_owner_settle() {
    use cma_usage::budget::{OwnerBudget, TurnReservation};
    let policy = example_policy();
    let mut owner = OwnerBudget { day: 11, spent: 5, reserved: 40, token_units: Some([2, 3]), day_timezone: Some(policy.day_timezone.clone()) };
    let turn = TurnReservation::new(policy, 100);
    let actual = owner.settle_for_day(&turn, 12);
    assert(actual == Ok(()) && owner.day == 12 && owner.reserved == 10 && owner.spent == 30); // checks budget::ledger::owner_settlement_rule as owner_settle_day with check_owner_settle in owner_day_transition_preserves_open_liability
}

pub fn check_turn_revalidation() {
    use cma_usage::budget::{BudgetError, TurnReservation};
    let policy = example_policy();
    let mut turn = TurnReservation::new(policy, 100);
    let mut next = example_policy();
    next.input_token_units = 4;
    let actual = turn.revalidate_limits(&next);
    assert(actual == Err(BudgetError::Unavailable) && turn.reserved_units == 30); // checks budget::ledger::revalidated_turn_rule as revalidate_turn with check_turn_revalidation in turn_accounting_preserves_rates_liability_and_stop_order
}

pub fn check_owner_policy_limits() {
    use cma_usage::budget::BudgetError;
    let mut policy = example_policy();
    policy.usage_timeout_seconds = 301;
    let actual = policy.validate_limits();
    assert(actual == Err(BudgetError::InvalidPolicy));
}

pub fn check_model_limits() {
    use cma_platform::budget::request_model::validate_model;
    use cma_usage::budget::BudgetError;
    let actual = validate_model("sample", 1_048_577, true);
    assert(actual == Err(BudgetError::InvalidPolicy));
}

pub fn check_fingerprint() {
    use cma_platform::budget::request_model::valid_fingerprint;
    let mut bytes = Vec::new();
    bytes.push(b'G');
    let is_digest = valid_fingerprint(bytes.as_slice());
    assert(!is_digest);
}

pub fn check_request_quote() {
    use cma_platform::budget::request_model::quote_validated;
    use cma_usage::budget::{BudgetError, RequestModelPolicy};
    let policy = example_policy();
    let model = RequestModelPolicy { model: String::new(), input_overhead_tokens: 4 };
    let actual = quote_validated(&model, &policy, "", 5, 0, "0123456789abcdefABCDEF01234567890123456789abcdefABCDEF0123456789");
    assert(actual == Err(BudgetError::Unavailable));
}

pub fn check_evaluate_policy() {
    use cma_usage::budget::ClosureReason;
    let mut ledger = sample_period();
    let mut policy = endpoint_policy(String::new(), String::new());
    policy.cloud = None;
    let result = ledger.evaluate(&policy, 2, 40);
    assert(result is Ok && result->Ok_0.entered@.len() == 1 && result->Ok_0.entered@[0].reason == ClosureReason::MeteringUnavailable && ledger.reserved == 3 && ledger.evaluated_at == 40); // checks budget::period::evaluation_rule as period_evaluate with check_evaluate_policy in platform_evaluation_preserves_closure_order_and_revision_fences
}

pub fn check_apply_evaluation() {
    use cma_usage::budget::{apply_evaluation, ClosureReason};
    let mut ledger = sample_period();
    let result = apply_evaluation(&mut ledger, None, 40, 2);
    assert(result.entered@.len() == 1 && result.entered@[0].reason == ClosureReason::MeteringUnavailable && ledger.evaluated_at == 40); // checks budget::period::applied_evaluation_rule as period_apply_evaluation with check_apply_evaluation in platform_evaluation_preserves_closure_order_and_revision_fences
}

pub fn check_evaluate_closures() {
    use cma_usage::budget::{evaluate_closures, ClosureReason, SpendLevels};
    let mut closures = Vec::new();
    let result = evaluate_closures(&mut closures, 100, Some((83, SpendLevels { warning: 80, stop: 90, disposable: 83 })), 99, 2);
    assert(result.entered@.len() == 2 && result.entered@[0].reason == ClosureReason::SpendWarning && result.entered@[1].reason == ClosureReason::SpendStop); // checks budget::period::evaluate_closures_rule as period_evaluate_closures with check_evaluate_closures in platform_evaluation_preserves_closure_order_and_revision_fences
}

pub fn check_evidence() {
    use cma_usage::budget::evaluation_evidence;
    let mut policy = endpoint_policy(String::new(), String::new());
    policy.cloud = None;
    let mut ledger = sample_period();
    let result = evaluation_evidence(&mut ledger, &policy, 40);
    assert(result.is_none()); // checks budget::period::evaluation_evidence_rule as period_eval_evidence with check_evidence in platform_evaluation_preserves_closure_order_and_revision_fences
}

pub fn check_lift_revision() {
    use cma_usage::budget::{lift_allowed, Closure, ClosureReason};
    let mut closures = Vec::new();
    closures.push(Closure { reason: ClosureReason::SpendWarning, since: 20, settings_revision: 2, committed_at_entry: 80 });
    let can_lift = lift_allowed(closures.as_slice(), ClosureReason::SpendWarning, 2, true);
    assert(!can_lift); // checks budget::period::lift_allowed_rule as period_lift_revision with check_lift_revision in platform_evaluation_preserves_closure_order_and_revision_fences
}

pub fn check_transition() {
    use cma_usage::budget::{transition, Closure, ClosureReason, Evaluation};
    let mut closures = Vec::new();
    closures.push(Closure { reason: ClosureReason::SpendWarning, since: 20, settings_revision: 2, committed_at_entry: 80 });
    let mut changes = Evaluation { entered: Vec::new(), lifted: Vec::new() };
    transition(&mut closures, ClosureReason::SpendWarning, false, true, true, (30, 2, 0), &mut changes);
    assert(changes.lifted@.len() == 0 && closures@.len() == 1); // checks budget::period::transition_rule as period_transition with check_transition in platform_evaluation_preserves_closure_order_and_revision_fences
}

pub fn check_remove_closures() {
    use cma_usage::budget::{remove_closures, Closure, ClosureReason};
    let mut closures = Vec::new();
    closures.push(Closure { reason: ClosureReason::SpendWarning, since: 20, settings_revision: 2, committed_at_entry: 80 });
    closures.push(Closure { reason: ClosureReason::SpendStop, since: 21, settings_revision: 2, committed_at_entry: 83 });
    remove_closures(&mut closures, ClosureReason::SpendWarning);
    reveal_with_fuel(cma_usage::budget::retained_prefix, 4);
    assert(closures@.len() == 1 && closures@[0].reason == ClosureReason::SpendStop); // checks budget::period::removed_closures_rule as period_remove_closures with check_remove_closures in platform_evaluation_preserves_closure_order_and_revision_fences
}

pub fn check_closure_exists() {
    use cma_usage::budget::{closure_exists, Closure, ClosureReason};
    let mut closures = Vec::new();
    closures.push(Closure { reason: ClosureReason::SpendWarning, since: 20, settings_revision: 2, committed_at_entry: 80 });
    let found = closure_exists(closures.as_slice(), ClosureReason::SpendStop);
    assert(!found); // checks budget::period::closure_exists_rule as period_find_closure with check_closure_exists in platform_evaluation_preserves_closure_order_and_revision_fences
}

pub fn check_capacity_constructor() {
    use cma_usage::capacity_bounds::CapacityBounds;
    let result = CapacityBounds::ordered(1, 2, 4, 3);
    assert(result.is_none()); // checks capacity_bounds::capacity_bounds_rule as capacity_bounds_constructor with check_capacity_constructor in configured_capacity_requires_ordered_nonzero_dimensions
}

pub fn check_capacity_request_constructor() {
    use cma_usage::capacity_bounds::RequestedCapacity;
    let result = RequestedCapacity::nonzero(4, 0);
    assert(result.is_none()); // checks capacity_bounds::capacity_request_rule as capacity_request_constructor with check_capacity_request_constructor in configured_capacity_requires_ordered_nonzero_dimensions
}

pub fn check_count_constructor() {
    use cma_usage::limits::CountLimit;
    let result = CountLimit::nonzero(Some(0));
    assert(result.is_none()); // checks limits::count_limit_rule as count_limit_constructor with check_count_constructor in configured_capacity_requires_ordered_nonzero_dimensions
}

pub fn check_reserve_fits() {
    let result = cma_usage::admission::reserve_fits(Some(5), Some(4));
    assert(!result); // checks admission::reserve_fits_rule as admission_reserve_fits with check_reserve_fits in configured_capacity_requires_ordered_nonzero_dimensions
}

pub fn check_admission_reserves_fit() {
    use cma_usage::admission::{AdmissionCeilings, ExistingReserve};
    let policy = AdmissionCeilings {
        registrations: Some(0), retained_homes: Some(2), active_sessions: Some(4), owner_active_sessions: None,
        existing_reserve: ExistingReserve { retained_homes: Some(2), active_sessions: Some(5) },
    };
    let result = policy.reserves_fit();
    assert(!result); // checks admission::reserves_fit_rule as admission_reserves_fit with check_admission_reserves_fit in configured_capacity_requires_ordered_nonzero_dimensions
}


pub fn check_operator_conversion() {
    use cma_usage::budget::OperatorAdmissionState;
    let state = OperatorAdmissionState::from(None);
    assert(state is Open); // checks budget::spend::operator_stop_rule as operator_stop_conversion with check_operator_conversion in admission_closure_views_distinguish_warning_from_stop
}

pub fn check_fresh_commitment_refusal() {
    use cma_usage::admission::AdmissionRefusal;
    use cma_usage::budget::{OperatorAdmissionState, PlatformAdmissionState};
    let state = PlatformAdmissionState {
        configured: true, closures: Vec::new(), operator_control: OperatorAdmissionState::Unreadable,
    };
    let actual = state.commitment_refusal();
    assert(actual == Some(AdmissionRefusal::Paused)); // checks budget::spend::fresh_commitment_refusal_rule as fresh_commitment_refusal with check_fresh_commitment_refusal in admission_closure_views_distinguish_warning_from_stop
}

pub fn check_commitment_closed() {
    use cma_usage::budget::{OperatorAdmissionState, PlatformAdmissionState};
    let state = PlatformAdmissionState {
        configured: true, closures: Vec::new(), operator_control: OperatorAdmissionState::Unreadable,
    };
    let actual = state.closed_for_commitments();
    assert(actual); // checks budget::spend::commitment_closed_rule as commitment_closed with check_commitment_closed in admission_closure_views_distinguish_warning_from_stop
}

fn warning_entry() -> (entry: cma_usage::budget::Closure)
    ensures entry.reason == cma_usage::budget::ClosureReason::SpendWarning,
{
    use cma_usage::budget::{Closure, ClosureReason};
    Closure { reason: ClosureReason::SpendWarning, since: 20, settings_revision: 7, committed_at_entry: 80 }
}

pub fn check_registration_closed() {
    use cma_usage::budget::{OperatorAdmissionState, PlatformAdmissionState};
    let mut closures = Vec::new();
    closures.push(warning_entry());
    let state = PlatformAdmissionState {
        configured: true, closures, operator_control: OperatorAdmissionState::Open,
    };
    let actual = state.closed_for_registration();
    assert(actual); // checks budget::spend::registration_closed_rule as registration_closed with check_registration_closed in admission_closure_views_distinguish_warning_from_stop
}

pub fn check_ledger_commitment_closed() {
    use cma_usage::budget::ClosureReason;
    let mut ledger = sample_period();
    ledger.closures.push(warning_entry());
    assert forall|i: int| 0 <= i < ledger.closures@.len()
        implies (#[trigger] ledger.closures@[i]).reason == ClosureReason::SpendWarning by {
        assert(i == 0);
    }
    let actual = ledger.closed_for_commitments();
    assert(!actual); // checks budget::period::ledger_commitment_closed_rule as ledger_commitment_closed with check_ledger_commitment_closed in admission_closure_views_distinguish_warning_from_stop
}

pub fn check_ledger_registration_closed() {
    let mut ledger = sample_period();
    ledger.closures.push(warning_entry());
    let actual = ledger.closed_for_registration();
    assert(actual); // checks budget::period::ledger_registration_closed_rule as ledger_registration_closed with check_ledger_registration_closed in admission_closure_views_distinguish_warning_from_stop
}

pub fn check_evaluation_changed() {
    use cma_usage::budget::{ClosureReason, Evaluation};
    let mut lifted = Vec::new();
    lifted.push(ClosureReason::SpendStop);
    let result = Evaluation { entered: Vec::new(), lifted };
    let actual = result.changed();
    assert(actual); // checks budget::period::evaluation_changed_rule as evaluation_changed with check_evaluation_changed in platform_evaluation_preserves_closure_order_and_revision_fences
}

pub fn check_open_period(start: String, end: String)
    requires
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(start@), Some(10)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(end@), Some(100)),
{
    use cma_usage::budget::PlatformPeriodLedger;
    let policy = endpoint_policy(start, end);
    assert(cma_usage::budget::ordered_timestamps(&policy, 10, 100));
    let actual = PlatformPeriodLedger::open(&policy, 7);
    assert(actual is Ok && actual->Ok_0.settings_revision == 7 && actual->Ok_0.spent == 0 && actual->Ok_0.reserved == 0 && actual->Ok_0.adjustments == 0 && actual->Ok_0.evaluated_at == 0 && actual->Ok_0.revision == 0 && actual->Ok_0.cloud.is_none() && actual->Ok_0.closures@.len() == 0); // checks budget::period::opened_period_rule as opened_period with check_open_period in platform_budget_policy_preserves_period_and_threshold_boundaries
}


pub fn check_admission_preview() {
    use cma_usage::budget::ClosureReason;
    let mut ledger = sample_period();
    ledger.closures.push(warning_entry());
    let mut policy = endpoint_policy(String::new(), String::new());
    policy.cloud = None;
    let actual = ledger.admission_state(&policy, 2, 40);
    assert(actual is Ok && actual->Ok_0.closures@.len() >= 1 && actual->Ok_0.closures@[0].reason == ClosureReason::SpendWarning); // checks budget::period::admission_preview_rule as admission_preview with check_admission_preview in platform_evaluation_preserves_closure_order_and_revision_fences
}


pub fn check_requested_capacity_error() {
    use cma_types::CoreError;
    use cma_usage::capacity_bounds::RequestedCapacity;
    let result = RequestedCapacity::new(4, 0);
    assert(result matches Err(CoreError::InvalidRequest(message)) && message@ == "resource capacity must have non-zero CPU and memory"@); // checks capacity_bounds::new_request_rule as requested_capacity_error with check_requested_capacity_error in configured_capacity_requires_ordered_nonzero_dimensions
}

pub fn check_capacity_bounds_error() {
    use cma_types::CoreError;
    use cma_usage::capacity_bounds::CapacityBounds;
    let result = CapacityBounds::new(1, 2, 4, 3);
    assert(result matches Err(CoreError::InvalidRequest(message)) && message@ == "capacity bounds require ordered, non-zero CPU and memory limits"@); // checks capacity_bounds::new_bounds_rule as capacity_bounds_error with check_capacity_bounds_error in configured_capacity_requires_ordered_nonzero_dimensions
}

pub fn check_count_limit_error() {
    use cma_types::CoreError;
    use cma_usage::limits::CountLimit;
    let result = CountLimit::new(Some(0));
    assert(result matches Err(CoreError::InvalidRequest(message)) && message@ == "a configured count limit must be greater than zero"@); // checks limits::new_count_limit_rule as count_limit_error with check_count_limit_error in configured_capacity_requires_ordered_nonzero_dimensions
}


pub fn check_admission_validation() {
    use cma_types::StoreError;
    use cma_usage::admission::{AdmissionCeilings, ExistingReserve};
    let policy = AdmissionCeilings {
        registrations: Some(0), retained_homes: Some(2), active_sessions: Some(4), owner_active_sessions: None,
        existing_reserve: ExistingReserve { retained_homes: Some(2), active_sessions: Some(5) },
    };
    let result = policy.validate();
    assert(result matches Err(StoreError::Malformed(message)) && message@ == "existing reserve exceeds its ceiling"@); // checks admission::admission_validation_rule as admission_validation with check_admission_validation in configured_capacity_requires_ordered_nonzero_dimensions
}

}

mod stored_parent;
mod stored_receipt;
mod stored_booking_day;
mod stored_terminal;
mod stored_outcomes;
mod stored_holds;
mod stored_applied;
mod allocation_deadline;
mod receipt_authority_client;
mod report_progress;
mod receipt_window_client;
mod receipt_query_plan_client;

mod parent_view_rules_client;
#[path = "credit_standing_client.rs"]
mod credit_standing;
mod usage_export_keys;
#[path = "visitor_allowance_client.rs"]
mod visitor_allowance;
mod measured_payload;
mod measured_records;
#[path = "cold_allocation_clock_client.rs"]
mod cold_allocation_clock;
mod retry_keys;
#[path = "controlled_report_update_client.rs"]
mod controlled_report_update;
mod report_submission;
mod report_diagnostics;
#[path = "report_snapshot_client.rs"]
mod report_snapshot;
mod report_options;
mod report_owner_allocation;
mod report_retirement;
mod report_view_admission;
mod report_view_finish;
mod report_admission;
mod owner_page_access;

#[path = "owner_labels_client.rs"]
mod owner_labels;
#[path = "billing_format_client.rs"]
mod billing_format;
mod measured_delivery;
mod measured_discovery;
mod measured_lease;
mod measured_bridge;
#[path = "usage_delivery_reconciliation_client.rs"]
mod usage_delivery_reconciliation;
#[path = "usage_outbox_rules_client.rs"]
mod usage_outbox_rules;
#[path = "allocated_stream_rules_client.rs"]
mod allocated_stream_rules;
#[path = "allocated_projection_rules_client.rs"]
mod allocated_projection_rules;
#[path = "allocated_payload_rules_client.rs"]
mod allocated_payload_rules;


#[path = "allocated_project_rules_client.rs"]
mod allocated_project_rules;
#[path = "allocated_inventory_rules_client.rs"]
mod allocated_inventory_rules;
#[path = "allocated_capture_rules_client.rs"]
mod allocated_capture_rules;
#[path = "allocated_producer_rules_client.rs"]
mod allocated_producer_rules;
#[path = "allocated_transport_rules_client.rs"]
mod allocated_transport_rules;
#[path = "nyxid_cursor_page_rules_client.rs"]
mod nyxid_cursor_page_rules;
#[path = "raw_allocation_rules_client.rs"]
mod raw_allocation_rules;
#[path = "allocation_read_rules_client.rs"]
mod allocation_read_rules;
#[path = "allocated_delivery_rules_client.rs"]
mod allocated_delivery_rules;
#[path = "completeness_delivery_rules_client.rs"]
mod completeness_delivery_rules;
#[path = "completeness_backfill_rules_client.rs"]
mod completeness_backfill_rules;
#[path = "completeness_publication_rules_client.rs"]
mod completeness_publication_rules;
#[path = "measured_completeness_rules_client.rs"]
mod measured_completeness_rules;
#[path = "measured_freeze_rules_client.rs"]
mod measured_freeze_rules;
#[path = "measured_prepare_rules_client.rs"]
mod measured_prepare_rules;
#[path = "measured_replay_rules_client.rs"]
mod measured_replay_rules;
#[path = "measured_index_capacity_rules_client.rs"]
mod measured_index_capacity_rules;
#[path = "measured_index_generation_rules_client.rs"]
mod measured_index_generation_rules;
#[path = "measured_index_model_rules_client.rs"]
mod measured_index_model_rules;
#[path = "measured_index_root_rules_client.rs"]
mod measured_index_root_rules;
#[path = "measured_index_reader_rules_client.rs"]
mod measured_index_reader_rules;
#[path = "measured_index_writer_rules_client.rs"]
mod measured_index_writer_rules;
#[path = "measured_index_backfill_rules_client.rs"]
mod measured_index_backfill_rules;
#[path = "measured_ledger_rules_client.rs"]
mod measured_ledger_rules;
#[path = "billing_day_rules_client.rs"]
mod billing_day_rules;
#[path = "billing_amount_rules_client.rs"]
mod billing_amount_rules;
#[path = "measured_preview_rules_client.rs"]
mod measured_preview_rules;
#[path = "measured_transaction_rules_client.rs"]
mod measured_transaction_rules;
#[path = "measured_publication_rules_client.rs"]
mod measured_publication_rules;
#[path = "measured_repair_cli_rules_client.rs"]
mod measured_repair_cli_rules;
#[path = "measured_repair_rules_client.rs"]
mod measured_repair_rules;
#[path = "budget_evaluation_rules_client.rs"]
mod budget_evaluation_rules;
#[path = "budget_transition_rules_client.rs"]
mod budget_transition_rules;
#[path = "budget_baseline_rules_client.rs"]
mod budget_baseline_rules;
#[path = "budget_counter_rules_client.rs"]
mod budget_counter_rules;
#[path = "budget_counter_accounting_rules_client.rs"]
mod budget_counter_accounting_rules;
#[path = "budget_period_storage_rules_client.rs"]
mod budget_period_storage_rules;
#[path = "budget_stop_authority_rules_client.rs"]
mod budget_stop_authority_rules;
#[path = "budget_stop_source_rules_client.rs"]
mod budget_stop_source_rules;
#[path = "budget_cancellation_rules_client.rs"]
mod budget_cancellation_rules;
#[path = "budget_spend_ledger_rules_client.rs"]
mod budget_spend_ledger_rules;
#[path = "budget_request_rules_client.rs"]
mod budget_request_rules;

#[path = "cold_allocation_rules_client.rs"]
mod cold_allocation_rules;
#[path = "allocation_rollup_rules_client.rs"]
mod allocation_rollup_rules;
mod allocation_bucket_read_client;
mod allocation_bucket_schema_client;
mod allocation_bucket_lease_client;
mod allocation_bucket_worker_client;
mod allocation_maintenance_client;
mod report_trace_client;
mod usage_snapshot_read_client;
mod on_demand_view_client;
mod report_warmer_client;
mod report_schema_client;
mod report_lifecycle_client;
mod report_work_client;
mod report_inventory_client;
mod usage_store_client;
mod usage_lifecycle_fold_client;
mod usage_save_custody_client;
mod usage_rebaseline_contract_client;
mod aggregate_projection_writer_client;
mod retained_report_view_client;
mod scoped_report_reads_client;
mod report_pressure_client;
mod report_store_startup_client;
mod inventory_budget_client;
mod inventory_linkage_client;
mod inventory_snapshot_client;
mod inventory_driver_client;
mod admission_count_client;
mod admission_history_client;
mod admission_history_shape_client;
mod nyxid_response_client;
mod nyxid_pagination_client;
mod delivery_worker_client;
mod billing_lease_client;
mod billing_provider_gate_client;
mod billing_store_client;
mod checkpoint_authority_client;
mod checkpoint_mode_client;
mod billing_migration_client;
mod platform_write_client;
mod admission_session_client;
mod fresh_admission_client;
mod home_room_client;
mod launch_home_client;
mod global_admission_client;
mod sandbox_owner_quota_client;
mod registration_capacity_client;
mod operator_ceilings_client;
mod shared_child_capacity_client;
mod request_budget_charge_client;
mod request_budget_outcome_client;
mod request_budget_wait_client;
mod source_metric_wire_client;
mod fleet_display_client;

mod report_projection_client;
