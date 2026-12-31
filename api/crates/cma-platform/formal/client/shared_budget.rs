use vstd::prelude::*;

verus! {

fn shared_policy() -> (policy: cma_platform::budget::BudgetPolicy)
    ensures
        policy.input_token_units == 2,
        policy.output_token_units == 3,
        policy.max_unobserved_units == 4,
        policy.turn_limit == 30,
        policy.usage_timeout_seconds == 10,
{
    cma_platform::budget::BudgetPolicy {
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

fn shared_endpoint(start: String, end: String) -> (policy: cma_platform::budget::PlatformBudgetPolicy)
    ensures
        policy.period_start == start,
        policy.period_end == end,
        policy.cloud == Some(cma_platform::budget::CloudSpendPolicy {
            run_rate_units_per_day: 1, max_observation_age_seconds: 100,
        }),
        policy.period_cap == 101 && policy.warning_percent == 80 && policy.stop_percent == 90,
        policy.protected_reserve == 4 && policy.lag_allowance == 3,
{
    use cma_platform::budget::{CloudSpendPolicy, PlatformBudgetPolicy};
    PlatformBudgetPolicy {
        period_cap: 101, period_start: start, period_end: end,
        warning_percent: 80, stop_percent: 90, protected_reserve: 4, lag_allowance: 3,
        cloud: Some(CloudSpendPolicy { run_rate_units_per_day: 1, max_observation_age_seconds: 100 }),
    }
}

pub fn check_owner_policy_limits_shared() {
    use cma_platform::budget::BudgetError;
    let mut policy = shared_policy();
    policy.usage_timeout_seconds = 301;
    let actual = policy.validate_limits();
    assert(actual == Err(BudgetError::InvalidPolicy)); // checks budget::policy_limits_rule as owner_policy_limits with shared_budget::check_owner_policy_limits_shared in budget_policy_validates_policy_bounds_before_valuation
}

pub fn check_platform_period_bounds_shared(start: String, end: String)
    requires
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(start@), Some(10)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(end@), Some(100)),
{
    let policy = shared_endpoint(start, end);
    assert(cma_platform::budget::platform::ordered_timestamps(&policy, 10, 100));
    let actual = policy.period_bounds();
    assert(actual == Ok((10, 100))); // checks budget::platform::platform_period_bounds_rule as platform_period_bounds with shared_budget::check_platform_period_bounds_shared in budget_period_binds_the_start_and_end_to_exact_utc_seconds
}

pub fn check_valid_platform_policy_shared() {
    use cma_platform::budget::BudgetError;
    let mut policy = shared_endpoint(String::new(), String::new());
    policy.warning_percent = 90;
    let actual = policy.validate();
    assert(actual == Err(BudgetError::InvalidPolicy)); // checks budget::platform::platform_valid_rule as platform_validate with shared_budget::check_valid_platform_policy_shared in budget_levels_preserve_order_rounding_and_reserve
}

pub fn check_fingerprint_shared() {
    use cma_platform::budget::request_model::valid_fingerprint;
    let mut bytes = Vec::new();
    bytes.push(b'G');
    let is_digest = valid_fingerprint(bytes.as_slice());
    assert(!is_digest); // checks budget::request_model::fingerprint_rule as request_fingerprint with shared_budget::check_fingerprint_shared in budget_quote_binds_model_fingerprint_and_token_units
}

pub fn check_model_limits_shared() {
    use cma_platform::budget::{request_model::validate_model, BudgetError};
    let actual = validate_model("sample", 1_048_577, true);
    assert(actual == Err(BudgetError::InvalidPolicy)); // checks budget::request_model::valid_model_rule as request_model with shared_budget::check_model_limits_shared in request_model_policy_preserves_name_and_overhead_bounds
}

pub fn check_request_quote_shared() {
    use cma_platform::budget::{request_model::quote_validated, BudgetError, RequestModelPolicy};
    let policy = shared_policy();
    let model = RequestModelPolicy { model: String::new(), input_overhead_tokens: 4 };
    let actual = quote_validated(&model, &policy, "", 5, 0, "0123456789abcdefABCDEF01234567890123456789abcdefABCDEF0123456789");
    assert(actual == Err(BudgetError::Unavailable)); // checks budget::request_model::request_quote_rule as request_quote_adapter with shared_budget::check_request_quote_shared in budget_quote_binds_model_fingerprint_and_token_units
}

pub fn check_requested_model_admission(policy: &cma_platform::budget::RequestModelPolicy) {
    use cma_platform::budget::{BudgetError, RequestModelPolicy};
    let result = policy.validate();
    assert(policy.input_overhead_tokens == 0 ==> result == Err(BudgetError::InvalidPolicy)); // checks budget::request_model::requested_model_admission_rule as request_model_exact with shared_budget::check_requested_model_admission in request_model_policy_preserves_name_and_overhead_bounds
    let absent = RequestModelPolicy { model: String::new(), input_overhead_tokens: 1 };
    let mut name = String::new();
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        assert(vstd::utf8::encode_utf8(seq!['a']).len() == 1) by (compute);
        assert(!'a'.is_whitespace());
    }
    name.push_str("a");
    assert(name@ =~= seq!['a']);
    let valid = RequestModelPolicy { model: name, input_overhead_tokens: 1 };
    let missing = absent.validate();
    let accepted = valid.validate();
    assert(missing == Err(BudgetError::InvalidPolicy));
    assert(accepted == Ok(()));
}

pub fn check_cloud_wire_fields(rate: u64, age: u64) {
    use cma_platform::budget::{platform::cloud_wire_fields, CloudSpendPolicy};

    let fields = cloud_wire_fields(&CloudSpendPolicy {run_rate_units_per_day: rate, max_observation_age_seconds: age});
    assert(fields.0 == rate && fields.1 == age); // checks budget::platform::cloud_wire_fields_rule as cloud_wire_fields with shared_budget::check_cloud_wire_fields in budget_policy_wire_fields_keep_their_names_order_and_optionality
    let literal = cloud_wire_fields(&CloudSpendPolicy {run_rate_units_per_day: 23, max_observation_age_seconds: 17});
    assert(literal == (23, 17));
}

pub fn check_cloud_from_wire_fields(rate: u64, age: u64) {
    use cma_platform::budget::platform::cloud_from_wire_fields;

    let policy = cloud_from_wire_fields(rate, age);
    assert(policy.run_rate_units_per_day == rate && policy.max_observation_age_seconds == age); // checks budget::platform::cloud_from_wire_fields_rule as cloud_from_wire_fields with shared_budget::check_cloud_from_wire_fields in budget_policy_wire_fields_keep_their_names_order_and_optionality
    let literal = cloud_from_wire_fields(23, 17);
    assert(literal.run_rate_units_per_day == 23 && literal.max_observation_age_seconds == 17);
}

pub fn check_levels_wire_fields(warning: u64, stop: u64, disposable: u64) {
    use cma_platform::budget::{platform::levels_wire_fields, SpendLevels};

    let fields = levels_wire_fields(&SpendLevels {warning, stop, disposable});
    assert(fields == (warning, stop, disposable)); // checks budget::platform::levels_wire_fields_rule as levels_wire_fields with shared_budget::check_levels_wire_fields in budget_policy_wire_fields_keep_their_names_order_and_optionality
    let literal = levels_wire_fields(&SpendLevels {warning: 14, stop: 32, disposable: 58});
    assert(literal == (14, 32, 58));
}

pub fn check_levels_from_wire_fields(warning: u64, stop: u64, disposable: u64) {
    use cma_platform::budget::platform::levels_from_wire_fields;

    let levels = levels_from_wire_fields(warning, stop, disposable);
    assert(levels.warning == warning && levels.stop == stop && levels.disposable == disposable); // checks budget::platform::levels_from_wire_fields_rule as levels_from_wire_fields with shared_budget::check_levels_from_wire_fields in budget_policy_wire_fields_keep_their_names_order_and_optionality
    let literal = levels_from_wire_fields(14, 32, 58);
    assert(literal.warning == 14 && literal.stop == 32 && literal.disposable == 58);
}

}
