verus! {

pub open spec fn cloud_policy_rule(policy: &CloudSpendPolicy, result: Result<(), BudgetError>) -> bool {
    if 1 <= policy.run_rate_units_per_day <= 9_007_199_254_740_991
        && 1 <= policy.max_observation_age_seconds <= 9_007_199_254_740_991
    {
        result == Ok(())
    } else {
        result == Err(BudgetError::InvalidPolicy)
    }
}

pub open spec fn platform_levels_rule(
    policy: &PlatformBudgetPolicy, result: Result<SpendLevels, BudgetError>,
) -> bool {
    let warning = policy.period_cap as int * policy.warning_percent as int / 100;
    let stop = policy.period_cap as int * policy.stop_percent as int / 100;
    let disposable = stop - policy.protected_reserve - policy.lag_allowance;
    match result {
        Ok(levels) => 0 < disposable && levels.disposable == disposable
            && levels.warning == warning && levels.stop == stop,
        Err(error) => error == BudgetError::InvalidPolicy
            && (disposable <= 0 || warning > u64::MAX || stop > u64::MAX),
    }
}

pub open spec fn platform_values_rule(
    policy: &PlatformBudgetPolicy, result: Result<(), BudgetError>,
) -> bool {
    let exact_integer_limit: int = 9_007_199_254_740_991;
    if 1 <= policy.period_cap <= exact_integer_limit && policy.protected_reserve <= exact_integer_limit
        && policy.lag_allowance <= exact_integer_limit
        && 0 < policy.warning_percent < policy.stop_percent <= 100
    {
        result == Ok(())
    } else {
        result == Err(BudgetError::InvalidPolicy)
    }
}


pub open spec fn ordered_timestamps(policy: &PlatformBudgetPolicy, start: u64, end: u64) -> bool {
    &&& cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(policy.period_start@), Some(start))
    &&& cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(policy.period_end@), Some(end))
    &&& start < end
}

pub open spec fn platform_period_bounds_rule(
    policy: &PlatformBudgetPolicy, result: Result<(u64, u64), BudgetError>,
) -> bool {
    match result {
        Ok((start, end)) => ordered_timestamps(policy, start, end),
        Err(error) => error == BudgetError::InvalidPolicy
            && !(exists|start: u64, end: u64| #[trigger] ordered_timestamps(policy, start, end)),
    }
}

pub open spec fn platform_valid_rule(
    policy: &PlatformBudgetPolicy, result: Result<(), BudgetError>,
) -> bool {
    let valid = {
        &&& platform_values_rule(policy, Ok(()))
        &&& match policy.cloud {
            None => true,
            Some(cloud) => cloud_policy_rule(&cloud, Ok(())),
        }
        &&& exists|bounds: (u64, u64)| #[trigger] platform_period_bounds_rule(policy, Ok(bounds))
        &&& exists|levels: SpendLevels| #[trigger] platform_levels_rule(policy, Ok(levels))
    };
    if valid { result == Ok(()) } else { result == Err(BudgetError::InvalidPolicy) }
}

pub open spec fn cloud_wire_fields_rule(policy: &CloudSpendPolicy, fields: (u64, u64)) -> bool {
    fields.0 == policy.run_rate_units_per_day
        && fields.1 == policy.max_observation_age_seconds
}

pub open spec fn cloud_from_wire_fields_rule(rate: u64, age: u64, policy: &CloudSpendPolicy) -> bool {
    policy.run_rate_units_per_day == rate && policy.max_observation_age_seconds == age
}

pub open spec fn levels_wire_fields_rule(levels: &SpendLevels, fields: (u64, u64, u64)) -> bool {
    fields.0 == levels.warning && fields.1 == levels.stop && fields.2 == levels.disposable
}

pub open spec fn levels_from_wire_fields_rule(warning: u64, stop: u64, disposable: u64, levels: &SpendLevels) -> bool {
    levels.warning == warning && levels.stop == stop && levels.disposable == disposable
}

pub open spec fn platform_budget_wire_fields_rule(
    policy: &PlatformBudgetPolicy, fields: &PlatformBudgetWireFields<&str, &Option<CloudSpendPolicy>>,
) -> bool {
    &&& fields.period_cap == policy.period_cap
    &&& fields.period_start@ == policy.period_start@
    &&& fields.period_end@ == policy.period_end@
    &&& fields.warning_percent == policy.warning_percent
    &&& fields.stop_percent == policy.stop_percent
    &&& fields.protected_reserve == policy.protected_reserve
    &&& fields.lag_allowance == policy.lag_allowance
    &&& fields.cloud == &policy.cloud
}

pub open spec fn platform_budget_from_wire_fields_rule(
    fields: &PlatformBudgetWireFields<String, Option<CloudSpendPolicy>>, policy: &PlatformBudgetPolicy,
) -> bool {
    &&& fields.period_cap == policy.period_cap
    &&& fields.period_start@ == policy.period_start@
    &&& fields.period_end@ == policy.period_end@
    &&& fields.warning_percent == policy.warning_percent
    &&& fields.stop_percent == policy.stop_percent
    &&& fields.protected_reserve == policy.protected_reserve
    &&& fields.lag_allowance == policy.lag_allowance
    &&& fields.cloud == policy.cloud
}

}
