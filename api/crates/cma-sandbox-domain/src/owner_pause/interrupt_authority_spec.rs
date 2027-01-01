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

#[verifier::prophetic]
pub open spec fn credit_interrupt_identity_rule<'a, D, F: FnOnce(&'a D, &'a D) -> bool>(
    expected: CreditInterruptIdentity<'_>,
    actual: CreditInterruptIdentity<'_>,
    facts: CreditInterruptFacts<'_>,
    saved_dispatch: Option<&'a D>,
    work_dispatch: Option<&'a D>,
    dispatch_equal: F,
    accepted: bool,
) -> bool {
    let qualified =
        (actual.source_reference@, actual.command@, actual.authority@, actual.correlation@, actual.key_digest@)
            == (expected.source_reference@, expected.command@, expected.authority@, expected.correlation@, expected.key_digest@)
        && actual.policy == (if expected.policy == 0 { 1 } else { expected.policy })
        && credit_interrupt_dispatch_qualified(facts);
    if qualified {
        match (saved_dispatch, work_dispatch) {
            (Some(saved), Some(work)) => dispatch_equal.ensures((saved, work), accepted),
            (None, None) => accepted,
            _ => !accepted,
        }
    } else {
        !accepted
    }
}

#[verifier::prophetic]
pub open spec fn credit_interrupt_candidate_rule<'a, R, F: FnOnce(&'a R, &'a R) -> bool>(
    original: &'a R, candidate: &'a R, original_deadline: &str, candidate_deadline: &str,
    terminal: bool, receipt_equal: F, accepted: bool,
) -> bool {
    if !terminal && candidate_deadline@ == original_deadline@ {
        receipt_equal.ensures((original, candidate), accepted)
    } else {
        !accepted
    }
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

pub open spec fn credit_interrupt_dispatch_qualified(facts: CreditInterruptFacts<'_>) -> bool {
    let personal = match facts.owner {
        ResourceOwner::Person { subject } => subject.0@ == facts.payer.0@,
        ResourceOwner::Organization { .. } => false,
    };
    let internal = match facts.actor {
        ResourceActor::Api { subject, delegation_id } =>
            subject.0@ == facts.internal_subject@ && delegation_id.is_none(),
        _ => false,
    };
    personal && internal
        && (facts.valid_episode, facts.interrupt, facts.api_source, facts.has_grant, facts.has_replay_principal)
            == (true, true, true, false, false)
}

#[verifier::prophetic]
pub open spec fn credit_interrupt_dispatch_one_answer<'a, D, F: FnOnce(&'a D, &'a D) -> bool>(
    facts: CreditInterruptFacts<'_>, saved: Option<&'a D>, work: Option<&'a D>, equal: F,
) -> bool {
    credit_interrupt_dispatch_qualified(facts) ==> match (saved, work) {
        (Some(stored), Some(requested)) => super::credit_comparison_one_answer(equal, (stored, requested)),
        _ => true,
    }
}

}
