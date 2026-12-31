verus! {

pub open spec fn credit_interrupt_marker_rule<T>(
    marker: Result<Option<T>, ()>, dispatch: bool, route: CreditInterruptMarker<T>,
) -> bool {
    match route {
        CreditInterruptMarker::Ordinary => marker == Ok(None) && !dispatch,
        CreditInterruptMarker::Credit(original) => marker == Ok(Some(original)),
        CreditInterruptMarker::Corrupt => marker.is_err() || (marker == Ok(None) && dispatch),
    }
}

pub open spec fn credit_interrupt_identity_rule(
    expected: CreditInterruptIdentity<'_>,
    actual: CreditInterruptIdentity<'_>,
    facts: CreditInterruptFacts,
    accepted: bool,
) -> bool {
    accepted <==> (
        (actual.source_reference@, actual.command@, actual.authority@, actual.correlation@, actual.key_digest@)
            == (expected.source_reference@, expected.command@, expected.authority@, expected.correlation@, expected.key_digest@)
        && actual.policy == (if expected.policy == 0 { 1 } else { expected.policy })
        && (facts.valid_episode, facts.interrupt, facts.personal_owner, facts.internal_actor,
            facts.api_source, facts.has_grant, facts.has_replay_principal, facts.dispatch_matches)
            == (true, true, true, true, true, false, false, true))
}

pub open spec fn credit_interrupt_candidate_rule(
    same_receipt: bool, original_deadline: &str, candidate_deadline: &str, terminal: bool, accepted: bool,
) -> bool {
    accepted <==> (same_receipt && !terminal && candidate_deadline@ == original_deadline@)
}

pub open spec fn credit_interrupt_live_custody_rule(
    sandbox: bool, agent: bool, policy: u64, expected_policy: u64, personal: Option<bool>, accepted: bool,
) -> bool {
    accepted <==> (sandbox && agent && policy == expected_policy
        && (personal.is_none() || personal == Some(true)))
}

pub open spec fn credit_interrupt_live_source_rule(
    terminal: bool, dispatch_generation: Option<u64>, expected_generation: u64, accepted: bool,
) -> bool {
    accepted <==> (!terminal && (dispatch_generation matches Some(generation) && generation == expected_generation))
}

pub open spec fn credit_interrupt_lookup_error_rule(
    failure: CreditInterruptLookupFailure, error: CreditInterruptLookupError,
) -> bool {
    &&& ((error is Conflict) <==> (failure is StaleClaim || failure is Conflict))
    &&& ((error is NotFound) <==> (failure is NotFound))
    &&& ((error is Corrupt) <==> (failure is Corrupt))
    &&& ((error is Unavailable) <==> (failure is Other))
}

}
