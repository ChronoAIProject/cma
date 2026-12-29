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

pub open spec fn checkpoint_advance_rule(
    exact: bool, before_version: u64, observed_version: u64,
    requested: &PhaseState, observed: &PhaseState, result: bool,
) -> bool {
    &&& result ==> exact && before_version < observed_version && *requested == *observed
    &&& (exact && before_version < observed_version && *requested == *observed) ==> result
}

pub open spec fn funding_claim_route_rule(required: bool, message: bool, configured: bool, result: FundingClaimRoute) -> bool {
    let must_reserve = required && message;
    &&& result is NoFundingNeeded ==> !must_reserve
    &&& result is FundingUnavailable ==> must_reserve && !configured
    &&& result is RequireFundedMessage ==> must_reserve && configured
}

pub open spec fn funded_dispatch_binding_rule(
    expected: &FundingDispatchTarget,
    generation: Option<u64>,
    operation: Option<(u64, bool)>,
    result: bool,
) -> bool {
    let right_receiver = generation == Some(expected.runtime_generation);
    let exact_proof = operation == Some((expected.operation_sequence, true));
    &&& result ==> right_receiver
    &&& result ==> exact_proof
    &&& right_receiver && exact_proof ==> result
}

} // verus!
