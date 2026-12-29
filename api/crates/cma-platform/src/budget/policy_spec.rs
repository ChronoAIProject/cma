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

pub open spec fn valid_fingerprint(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}

pub open spec fn request_quote_rule(
    policy: &BudgetPolicy, overhead: u64, model_matches: bool, input_bytes: u64,
    output_tokens: u64, fingerprint: Seq<u8>, result: Result<u64, BudgetError>,
) -> bool {
    let input_tokens = input_bytes as int + overhead;
    let units = input_tokens * policy.input_token_units + output_tokens as int * policy.output_token_units;
    let quoteable = model_matches
        && 1 <= input_bytes <= 32768 && 1 <= output_tokens <= 4096
        && fingerprint.len() == 64
        && (forall|i: int| 0 <= i < fingerprint.len() ==> valid_fingerprint(#[trigger] fingerprint[i]))
        && input_tokens <= u64::MAX && units <= i64::MAX;
    match result {
        Ok(value) => quoteable && value == units,
        Err(error) => !quoteable && error == BudgetError::Unavailable,
    }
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
