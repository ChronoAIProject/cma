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


}
