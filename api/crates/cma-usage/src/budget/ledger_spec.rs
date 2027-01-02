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



pub open spec fn copied_owner_rule(prior: &OwnerBudget, current: OwnerBudget) -> bool {
    current == *prior
}

pub open spec fn owner_zone_matches(ledger: &OwnerBudget, zone: &String) -> bool {
    match ledger.day_timezone {
        Some(previous) => previous@ == zone@,
        None => false,
    }
}

pub open spec fn accounting_day_available(ledger: &OwnerBudget, zone: &String, day: u64) -> bool {
    if owner_zone_matches(ledger, zone) {
        ledger.day <= day
    } else {
        ledger.spent == 0 && ledger.reserved == 0
    }
}

pub open spec fn carried_spend(ledger: &OwnerBudget, day: u64) -> u64 {
    if day > ledger.day { 0 } else { ledger.spent }
}

pub open spec fn advanced_owner_day_rule(
    prior: &OwnerBudget, current: &OwnerBudget, zone: &String, day: u64,
    result: Result<(), BudgetError>,
) -> bool {
    if accounting_day_available(prior, zone, day) {
        &&& result == Ok(())
        &&& current.day == day && current.day_timezone == Some(*zone)
        &&& current.spent == carried_spend(prior, day) && current.reserved == prior.reserved
        &&& current.token_units == prior.token_units
    } else {
        result == Err(BudgetError::Unavailable) && *current == *prior
    }
}

pub open spec fn owner_hold_rule(
    prior: &OwnerBudget, current: &OwnerBudget, policy: &BudgetPolicy, liability: u64,
    day: Result<u64, BudgetError>, result: Result<(), BudgetError>,
) -> bool {
    let units = [policy.input_token_units, policy.output_token_units];
    let reserved = prior.reserved as int + liability;
    if liability == 0 {
        result == Err(BudgetError::Unavailable) && *current == *prior
    } else if let Ok(day) = day {
        let spent = carried_spend(prior, day);
        let locked = (spent != 0 || prior.reserved != 0) && prior.token_units != Some(units);
        if !accounting_day_available(prior, &policy.day_timezone, day) || locked || reserved > u64::MAX {
            result == Err(BudgetError::Unavailable) && *current == *prior
        } else if spent + reserved > policy.owner_day_limit {
            result == Err(BudgetError::OwnerExhausted) && *current == *prior
        } else {
            result == Ok(()) && current.day == day && current.day_timezone == Some(policy.day_timezone)
                && current.spent == spent && current.reserved == reserved && current.token_units == Some(units)
        }
    } else {
        result == Result::<(), BudgetError>::Err(day->Err_0) && *current == *prior
    }
}

pub open spec fn owner_settlement_rule(
    prior: &OwnerBudget, current: &OwnerBudget, turn: &TurnReservation, day: u64,
    result: Result<(), BudgetError>,
) -> bool {
    let debit = if turn.final_usage_known || turn.observed >= turn.reserved_units {
        turn.observed
    } else {
        turn.reserved_units
    };
    let spent = carried_spend(prior, day) as int + debit;
    if accounting_day_available(prior, &turn.policy.day_timezone, day)
        && turn.reserved_units <= prior.reserved && spent <= i64::MAX
    {
        &&& result == Ok(())
        &&& current.day == day && current.day_timezone == Some(turn.policy.day_timezone)
        &&& current.spent == spent && current.reserved as int + turn.reserved_units == prior.reserved
        &&& current.token_units == prior.token_units
    } else {
        result == Err(BudgetError::Unavailable) && *current == *prior
    }
}
pub open spec fn revalidated_turn_rule(
    prior: &TurnReservation, current: &TurnReservation, policy: &BudgetPolicy, result: Result<(), BudgetError>,
) -> bool {
    let before = &prior.policy;
    let same_valuation = before.input_token_units == policy.input_token_units
        && before.output_token_units == policy.output_token_units && before.day_timezone@ == policy.day_timezone@;
    if same_valuation {
        &&& tightened_turn_rule(before, &current.policy, policy, prior.observed, result)
        &&& current.reserved_units == prior.reserved_units && current.observed == prior.observed
        &&& current.last_usage_at == prior.last_usage_at && current.final_usage_known == prior.final_usage_known
        &&& current.final_model_calls == prior.final_model_calls && current.stop == prior.stop
        &&& current.settled == prior.settled
    } else {
        result == Err(BudgetError::Unavailable) && *current == *prior
    }
}

}
