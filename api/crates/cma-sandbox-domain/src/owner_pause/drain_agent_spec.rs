verus! {

pub open spec fn credit_pause_drain_agent_result(facts: &CreditPauseAgentFacts<'_>, ready: bool) -> bool {
    ready <==> {
        &&& (facts.status is Ready || facts.status is Paused)
        &&& facts.turn is None
        &&& !facts.timeout
        &&& !facts.operation_lease
        &&& facts.cleanup_count == 0
        &&& facts.cleanup_not_before is None
        &&& !(facts.latest_skill matches Some(state) && state is Pending)
        &&& !facts.requested_stop
        &&& !(facts.operation matches Some(state) && (state is DispatchFenced || state is RecoveryRequired))
        &&& !(facts.first_message matches Some(state) && (
            state is DispatchFenced || state is WriteConfirmed || state is ExecutionObserved
                || state is RecoveryRequired
        ))
    }
}

}
