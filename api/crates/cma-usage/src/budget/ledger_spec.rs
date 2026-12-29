verus! {

pub open spec fn new_turn_rule(policy: BudgetPolicy, now: u64, result: TurnReservation) -> bool {
    result.policy == policy && result.reserved_units == policy.turn_limit
        && result.observed == 0 && result.last_usage_at == now
        && !result.final_usage_known && result.final_model_calls.is_none()
        && result.stop.is_none() && !result.settled
}

pub open spec fn settlement_debit_rule(reservation: &TurnReservation, result: u64) -> bool {
    if reservation.final_usage_known {
        result == reservation.observed
    } else {
        result >= reservation.observed && result >= reservation.reserved_units
            && (result == reservation.observed || result == reservation.reserved_units)
    }
}

pub open spec fn stop_reason_rule(
    reservation: &TurnReservation, now: u64, result: Option<BudgetError>,
) -> bool {
    match reservation.stop {
        Some(_) => result == reservation.stop,
        None => {
            if reservation.last_usage_at <= now as int
                <= reservation.last_usage_at as int + reservation.policy.usage_timeout_seconds
            {
                result.is_none()
            } else {
                result == Some(BudgetError::Unavailable)
            }
        },
    }
}

pub open spec fn observe_rule(
    previous: &TurnReservation, current: &TurnReservation,
    input: u64, output: u64, now: u64, result: Result<(), BudgetError>,
) -> bool {
    let units = cma_platform::budget::valued_units(&previous.policy, input, output);
    if previous.observed <= units <= i64::MAX && now >= previous.last_usage_at && !previous.settled {
        &&& result == Ok(())
        &&& current.observed == units && current.last_usage_at == now
        &&& current.policy == previous.policy
        &&& current.reserved_units == previous.reserved_units
        &&& current.final_usage_known == previous.final_usage_known
        &&& current.final_model_calls == previous.final_model_calls
        &&& current.settled == previous.settled
        &&& current.stop == if units + previous.policy.max_unobserved_units >= previous.policy.turn_limit
            && previous.stop.is_none() { Some(BudgetError::TurnExhausted) } else { previous.stop }
    } else {
        result == Err(BudgetError::Unavailable) && *previous == *current
    }
}

pub open spec fn tightened_turn_rule(
    prior: &BudgetPolicy, current: &BudgetPolicy, incoming: &BudgetPolicy, observed: u64,
    result: Result<(), BudgetError>,
) -> bool {
    &&& current.turn_limit <= prior.turn_limit && current.turn_limit <= incoming.turn_limit
    &&& (current.turn_limit == prior.turn_limit || current.turn_limit == incoming.turn_limit)
    &&& current.max_calls_per_turn <= prior.max_calls_per_turn
    &&& current.max_calls_per_turn <= incoming.max_calls_per_turn
    &&& (current.max_calls_per_turn == prior.max_calls_per_turn
        || current.max_calls_per_turn == incoming.max_calls_per_turn)
    &&& current.max_unobserved_units >= prior.max_unobserved_units
    &&& current.max_unobserved_units >= incoming.max_unobserved_units
    &&& (current.max_unobserved_units == prior.max_unobserved_units
        || current.max_unobserved_units == incoming.max_unobserved_units)
    &&& current.usage_timeout_seconds <= prior.usage_timeout_seconds
    &&& current.usage_timeout_seconds <= incoming.usage_timeout_seconds
    &&& (current.usage_timeout_seconds == prior.usage_timeout_seconds
        || current.usage_timeout_seconds == incoming.usage_timeout_seconds)
    &&& current.owner_day_limit == prior.owner_day_limit
    &&& current.input_token_units == prior.input_token_units
    &&& current.output_token_units == prior.output_token_units
    &&& current.day_timezone == prior.day_timezone
    &&& cma_platform::budget::headroom_rule(current, observed, result)
}


}
