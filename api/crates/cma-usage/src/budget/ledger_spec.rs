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
    let units = super::valued_units(&previous.policy, input, output);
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
    &&& super::headroom_rule(current, observed, result)
}


pub open spec fn observed_liability_rule(
    prior: &OwnerBudget, current: &OwnerBudget,
    previous_turn: &TurnReservation, current_turn: &TurnReservation,
    result: Result<(), BudgetError>,
) -> bool {
    let possible = previous_turn.observed as int + previous_turn.policy.max_unobserved_units;
    let required = if possible > previous_turn.reserved_units { possible } else { previous_turn.reserved_units as int };
    let updated = prior.reserved as int + required - previous_turn.reserved_units;
    if possible <= u64::MAX && updated <= i64::MAX {
        &&& result == Ok(())
        &&& current.reserved == updated
        &&& current.day == prior.day && current.spent == prior.spent
        &&& current.token_units == prior.token_units && current.day_timezone == prior.day_timezone
        &&& current_turn.reserved_units == required
        &&& current_turn.policy == previous_turn.policy && current_turn.observed == previous_turn.observed
        &&& current_turn.last_usage_at == previous_turn.last_usage_at
        &&& current_turn.final_usage_known == previous_turn.final_usage_known
        &&& current_turn.final_model_calls == previous_turn.final_model_calls
        &&& current_turn.stop == previous_turn.stop && current_turn.settled == previous_turn.settled
    } else {
        result == Err(BudgetError::Unavailable) && *current == *prior && *current_turn == *previous_turn
    }
}


}
