verus! {

pub open spec fn dispatch_readback_rule(identity: bool, digest: bool, state: &PhaseState, result: DispatchReadback) -> bool {
    let exact = identity && digest;
    &&& (result is CheckpointChanged) == !exact
    &&& (result is ReconciliationRequired) == (exact && state is InFlight)
    &&& (result is Current) == (exact && !(state is InFlight))
}

pub open spec fn failed_dispatch_plan_rule(exact: bool, state: &PhaseState, limit: u64, result: FailedDispatchPlan) -> bool {
    let exceeds_limit = match state {
        PhaseState::Settled(Effect::Finished { spent }) => *spent > limit,
        _ => false,
    };
    &&& (result is CheckpointChanged) == !exact
    &&& (result is SettleReservedAsNotStarted) == (exact && state is Reserved)
    &&& (result is ReconciliationRequired) == (exact && (state is InFlight || exceeds_limit))
    &&& (result is ReturnSettled) == (exact && state is Settled && !exceeds_limit)
    &&& match (result, state) {
        (FailedDispatchPlan::ReturnSettled(effect), PhaseState::Settled(stored)) => effect == *stored,
        (FailedDispatchPlan::ReturnSettled(_), _) => false,
        _ => true,
    }
}

pub open spec fn funding_reconciliation_rule(exact: bool, terminal: bool, state: &PhaseState, result: FundingReconciliation) -> bool {
    let may_release = terminal && state is Reserved;
    &&& (result is CheckpointChanged) == !exact
    &&& (result is ObserveGateway) == (exact && state is InFlight)
    &&& (result is SettleReservedAsNotStarted) == (exact && may_release)
    &&& (result is Retain) == (exact && !(state is InFlight) && !may_release)
}

} // verus!
