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

pub open spec fn owner_budget_rule(
    enabled: bool, selected: Option<&BudgetPolicy>, default: Option<&BudgetPolicy>,
    result: Option<&BudgetPolicy>,
) -> bool {
    &&& !enabled ==> result is None
    &&& enabled && selected is Some ==> result == selected
    &&& enabled && selected is None ==> result == default
}

pub open spec fn request_model_policy_rule(
    model_bytes: usize, trimmed: bool, overhead: u64, result: Result<(), BudgetError>,
) -> bool {
    let allowed = trimmed && 1 <= model_bytes <= 128 && 1 <= overhead <= 1_048_576;
    if allowed { result == Ok(()) } else { result == Err(BudgetError::InvalidPolicy) }
}

pub open spec fn omit_budget_rule(
    enabled: bool, has_platform: bool, has_default: bool, has_owners: bool, has_requests: bool,
    omitted: bool,
) -> bool {
    omitted <==> !enabled && !has_platform && !has_default && !has_owners && !has_requests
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

pub open spec fn owner_budget_wire_fields_rule(policy: &BudgetPolicy, fields: &BudgetPolicyWireFields<&str>) -> bool {
    &&& fields.owner_day_limit == policy.owner_day_limit
    &&& fields.turn_limit == policy.turn_limit
    &&& fields.max_calls_per_turn == policy.max_calls_per_turn
    &&& fields.day_timezone@ == policy.day_timezone@
    &&& fields.input_token_units == policy.input_token_units
    &&& fields.output_token_units == policy.output_token_units
    &&& fields.max_unobserved_units == policy.max_unobserved_units
    &&& fields.usage_timeout_seconds == policy.usage_timeout_seconds
}

pub open spec fn owner_budget_from_wire_fields_rule(fields: &BudgetPolicyWireFields<String>, policy: &BudgetPolicy) -> bool {
    &&& fields.owner_day_limit == policy.owner_day_limit
    &&& fields.turn_limit == policy.turn_limit
    &&& fields.max_calls_per_turn == policy.max_calls_per_turn
    &&& fields.day_timezone@ == policy.day_timezone@
    &&& fields.input_token_units == policy.input_token_units
    &&& fields.output_token_units == policy.output_token_units
    &&& fields.max_unobserved_units == policy.max_unobserved_units
    &&& fields.usage_timeout_seconds == policy.usage_timeout_seconds
}

}
