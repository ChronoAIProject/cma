verus! {

pub open spec fn replay_permit_equal_spec(
    stored: &RuntimeTransitionPermit<RuntimeHandle>,
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
) -> bool {
    &&& stored.runtime.0@ == presented.runtime.0@
    &&& stored.generation == presented.generation
    &&& stored.controller_uid@ == presented.controller_uid@
    &&& stored.resource_version@ == presented.resource_version@
    &&& stored.operation_id@ == presented.operation_id@
    &&& stored.action == presented.action
}

pub open spec fn replay_permit_equal_result(
    stored: &RuntimeTransitionPermit<RuntimeHandle>,
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
    result: bool,
) -> bool {
    &&& ((stored.controller_uid@ != ""@ || presented.controller_uid@ != ""@) ==> result == replay_permit_equal_spec(stored, presented))
    &&& ((stored.controller_uid@ == ""@ && presented.controller_uid@ == ""@) ==> result == replay_permit_equal_spec(stored, presented))
}

pub open spec fn permits_authorize<Delay, Wake>(
    stored: Result<Option<RuntimeTransitionPermit<RuntimeHandle>>, PhaseBError<Delay, Wake>>,
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
) -> bool {
    stored matches Ok(Some(permit)) && exists|flag: bool|
        #[trigger] replay_permit_equal_result(&permit, presented, flag) && flag
}

pub open spec fn stored_compared_relation<Delay, Wake>(
    stored: Result<Option<RuntimeTransitionPermit<RuntimeHandle>>, PhaseBError<Delay, Wake>>,
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
    compared: Result<bool, PhaseBError<Delay, Wake>>,
) -> bool {
    &&& (stored matches Ok(Some(permit)) ==> (permit.operation_id@ != ""@ ==> (compared matches Ok(flag) && replay_permit_equal_result(&permit, presented, flag))))
    &&& (stored matches Ok(Some(permit)) ==> (permit.operation_id@ == ""@ ==> (compared matches Ok(flag) && replay_permit_equal_result(&permit, presented, flag))))
    &&& (stored matches Ok(None) ==> compared matches Ok(flag) && !flag)
    &&& (stored matches Err(error) ==> compared == Err(error))
}

pub open spec fn unavailable_outcome(outcome: Result<bool, ReplayScopeError>) -> bool {
    outcome matches Err(error)
        && error.failure is Unavailable
        && error.text@ == "retained provider scope temporarily unavailable"@
}

pub open spec fn refused_outcome(outcome: Result<bool, ReplayScopeError>) -> bool {
    outcome matches Err(error)
        && error.failure is Rejected
        && error.text@ == "retained provider scope refused"@
}

pub open spec fn unverified_outcome(outcome: Result<bool, ReplayScopeError>) -> bool {
    outcome matches Err(error)
        && error.failure is Rejected
        && error.text@ == "the original runtime image could not be verified"@
}

pub open spec fn scope_error_holds<Delay, Wake>(
    error: PhaseBError<Delay, Wake>,
    outcome: Result<bool, ReplayScopeError>,
) -> bool {
    match error {
        PhaseBError::CustodyLost => outcome matches Ok(flag) && !flag,
        PhaseBError::RetryAfter(_) => unavailable_outcome(outcome),
        PhaseBError::RetryNativeHomeAt { .. } => unavailable_outcome(outcome),
        PhaseBError::Fatal => refused_outcome(outcome),
        PhaseBError::CreateCredentialExpiry => refused_outcome(outcome),
        PhaseBError::RetainedRuntimeUnverified => unverified_outcome(outcome),
    }
}

pub open spec fn classed_native_retry<Delay, Wake>(error: PhaseBError<Delay, Wake>) -> bool {
    error matches PhaseBError::RetryNativeHomeAt { class: Some(_), .. }
}

pub open spec fn replay_scope_outcome_relation<Delay, Wake>(
    compared: Result<bool, PhaseBError<Delay, Wake>>,
    outcome: Result<bool, ReplayScopeError>,
) -> bool {
    &&& (compared matches Ok(valid) ==> outcome matches Ok(flag) && flag == valid)
    &&& (compared matches Err(error) ==> (!classed_native_retry(error) ==> scope_error_holds(error, outcome)))
    &&& (compared matches Err(error) ==> (classed_native_retry(error) ==> unavailable_outcome(outcome)))
}

pub open spec fn placement_flag_relation<Delay, Wake>(
    placement: Result<(), PhaseBError<Delay, Wake>>,
    compared: Result<bool, PhaseBError<Delay, Wake>>,
) -> bool {
    &&& (placement matches Ok(()) ==> compared matches Ok(flag) && flag)
    &&& (placement matches Err(error) ==> (!classed_native_retry(error) ==> compared == Err(error)))
    &&& (placement matches Err(error) ==> (classed_native_retry(error) ==> compared == Err(error)))
}

pub open spec fn placement_authorizes<Delay, Wake>(
    placement: Result<(), PhaseBError<Delay, Wake>>,
    outcome: Result<bool, ReplayScopeError>,
) -> bool {
    exists|compared: Result<bool, PhaseBError<Delay, Wake>>|
        #[trigger] placement_flag_relation(placement, compared)
            && replay_scope_outcome_relation(compared, outcome)
}

pub open spec fn replay_scope_gate_relation<Delay, Wake>(
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
    stored: Result<Option<RuntimeTransitionPermit<RuntimeHandle>>, PhaseBError<Delay, Wake>>,
    outcome: Result<bool, ReplayScopeError>,
) -> bool {
    exists|compared: Result<bool, PhaseBError<Delay, Wake>>|
        #[trigger] stored_compared_relation(stored, presented, compared)
            && replay_scope_outcome_relation(compared, outcome)
}

pub open spec fn replay_gate_result<Delay, Wake>(
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
    stored: Result<Option<RuntimeTransitionPermit<RuntimeHandle>>, PhaseBError<Delay, Wake>>,
    result: ReplayGate,
) -> bool {
    &&& (stored matches Ok(Some(permit)) ==> exists|flag: bool|
        #[trigger] replay_permit_equal_result(&permit, presented, flag)
            && (flag ==> (result matches ReplayGate::Authorized(carried)
                && replay_permit_equal_result(&carried, presented, flag)))
            && (!flag ==> (result matches ReplayGate::Early(outcome)
                && replay_scope_gate_relation::<Delay, Wake>(presented, stored, outcome))))
    &&& (stored matches Ok(None) ==> (result matches ReplayGate::Early(outcome)
        && replay_scope_gate_relation::<Delay, Wake>(presented, stored, outcome)))
    &&& (stored matches Err(error) ==> (result matches ReplayGate::Early(outcome)
        && replay_scope_gate_relation::<Delay, Wake>(presented, stored, outcome)))
}

pub open spec fn place_authorized_scope_result<Delay, Wake>(
    scope: RuntimeTransitionPermit<RuntimeHandle>,
    carried: RuntimeTransitionPermit<RuntimeHandle>,
    placement: Result<(), PhaseBError<Delay, Wake>>,
    outcome: Result<bool, ReplayScopeError>,
) -> bool {
    &&& replay_permit_equal_spec(&carried, &scope)
    &&& placement_authorizes(placement, outcome)
}
}
