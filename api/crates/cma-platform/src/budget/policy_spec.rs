verus! {

pub open spec fn policy_values_rule(policy: &BudgetPolicy, accepted: bool) -> bool {
    let maximum: int = 9_007_199_254_740_991;
    accepted <==>
        1 <= policy.owner_day_limit <= maximum
        && 1 <= policy.turn_limit <= maximum
        && 1 <= policy.max_unobserved_units <= maximum
        && 1 <= policy.input_token_units <= maximum
        && 1 <= policy.output_token_units <= maximum
        && policy.turn_limit <= policy.owner_day_limit
        && policy.max_unobserved_units < policy.turn_limit
        && 1 <= policy.usage_timeout_seconds <= 300
        && 1 <= policy.max_calls_per_turn <= 4_294_967_295
}

pub open spec fn valued_units(policy: &BudgetPolicy, input: u64, output: u64) -> int {
    input as int * policy.input_token_units + output as int * policy.output_token_units
}

pub open spec fn value_usage_rule(
    policy: &BudgetPolicy, input: u64, output: u64, result: Result<u64, BudgetError>,
) -> bool {
    let units = valued_units(policy, input, output);
    match result {
        Ok(value) => value == units && units <= i64::MAX,
        Err(error) => error == BudgetError::Unavailable && units > i64::MAX,
    }
}

pub open spec fn headroom_rule(
    policy: &BudgetPolicy, observed: u64, result: Result<(), BudgetError>,
) -> bool {
    if observed as int + policy.max_unobserved_units < policy.turn_limit {
        result == Ok(())
    } else {
        result == Err(BudgetError::TurnExhausted)
    }
}

}
