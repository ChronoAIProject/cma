verus! {
pub open spec fn startup_outcome_rule(result: Option<bool>, outcome: StartupOutcome) -> bool {
    &&& (outcome == StartupOutcome::Success <==> result == Some(true))
    &&& (outcome == StartupOutcome::Failure <==> result == Some(false))
    &&& (outcome == StartupOutcome::Cancelled <==> result is None)
}

pub open spec fn startup_cancelled_rule(finished: bool, emit: bool) -> bool {
    emit <==> !finished
}
}
