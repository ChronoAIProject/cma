verus! {

pub open spec fn budget_stop_scope_rule(
    agent: &str, generation: u64, stop: BudgetStopStamp<'_>, current: bool,
) -> bool {
    current <==> stop.agent@ == agent@ && stop.generation == generation
}

pub open spec fn budget_stop_retained_rule(
    expected: BudgetStopStamp<'_>, observed: Option<BudgetStopStamp<'_>>, current: bool,
) -> bool {
    current <==> (observed matches Some(stop)
        && stop.agent@ == expected.agent@
        && stop.generation == expected.generation
        && stop.turn == expected.turn
        && stop.reason == expected.reason)
}

pub open spec fn budget_stop_observation_rule<T, Error>(
    result: &Result<Option<T>, Error>, next: &BudgetStopObservation<T>,
) -> bool {
    match next {
        BudgetStopObservation::Observed(stop) => result matches Ok(Some(found)) && stop == found,
        BudgetStopObservation::Retry => result matches Ok(None),
        BudgetStopObservation::Unavailable => result is Err,
    }
}

pub open spec fn budget_stop_scope_matches(agent: &str, generation: u64, stop: BudgetStopStamp<'_>) -> bool {
    budget_stop_scope_rule(agent, generation, stop, true)
}

#[verifier::prophetic]
pub open spec fn budget_stop_current_input_rule<Input, R: FnOnce() -> Option<Input>>(
    agent: &str, generation: u64, stop: BudgetStopStamp<'_>, read: R, input: Option<Input>,
) -> bool {
    if budget_stop_scope_matches(agent, generation, stop) {
        read.ensures((), input)
    } else {
        input is None
    }
}

}
