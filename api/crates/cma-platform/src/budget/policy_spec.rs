verus! {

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

pub open spec fn budget_error_code_rule(error: BudgetError, code: &str) -> bool {
    &&& error is OwnerExhausted ==> code@ == "owner_budget_exhausted"@
    &&& error is TurnExhausted ==> code@ == "turn_budget_exhausted"@
    &&& (error is Unavailable || error is InvalidPolicy) ==> code@ == "budget_unavailable"@
    &&& error is PlatformExhausted ==> code@ == "platform_budget_exhausted"@
}

}
