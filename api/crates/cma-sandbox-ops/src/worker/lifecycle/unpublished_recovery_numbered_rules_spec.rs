use cma_sandbox_domain::lease::lease_facts;

verus! {
pub open spec fn numbered_quiescence_claim_rule(
    resource: &OperationResource,
    observed_sandbox: &str,
    claimed_sandbox: &str,
    status: SandboxStatus,
    retained: Option<&ActiveOpLease>,
    claim: &ActiveOpLease,
    admitted: bool,
) -> bool {
    let claimed = lease_facts(claim);
    admitted <==> resource is Sandbox
        && observed_sandbox@ == claimed_sandbox@
        && status is Rotating
        && claimed.1 is UpdateSandboxImage
        && claimed.7 is Executing
        && (retained matches Some(lease) && lease_facts(lease) == claimed)
}

pub open spec fn numbered_quiescence_confirmation_rule<E>(
    observed: Result<Confirmed<()>, E>, conflict: E, result: Result<(), E>,
) -> bool {
    match observed {
        Ok(value) if value is Applied || value is Replayed => result == Ok(()),
        Ok(_) => result == Err(conflict),
        Err(error) => result == Err(error),
    }
}

pub open spec fn numbered_quiescence_recovery_rule<T>(
    operation: &str, retained: Option<(&str, &T, bool)>, selected: Option<(&T, bool)>,
) -> bool {
    match selected {
        Some((value, settled)) => retained matches Some((id, original, completed))
            && id@ == operation@ && value == original && settled == completed,
        None => !(retained matches Some((id, _, _)) && id@ == operation@),
    }
}

pub open spec fn numbered_quiescence_failure_rule(
    failure: QuiescenceStoreFailure, route: QuiescenceFailureRoute,
) -> bool {
    &&& (route is CustodyLost) <==> failure is Conflict
    &&& (route is ExternalAction) <==> failure is Corrupt
    &&& (route is Transient) <==> failure is Other
}

pub open spec fn numbered_quiescence_retry_rule<Delay, Wake>(
    parked: bool, delay: Delay, result: PhaseBError<Delay, Wake>,
) -> bool {
    (result is Fatal && parked) || (result == PhaseBError::RetryAfter(delay) && !parked)
}
}
