verus! {
pub open spec fn suggestion_owner_scope_rule(agent: &str, work: &str, sandbox: &str, allowed: bool) -> bool {
    allowed <==> agent@ == work@ && work@ == sandbox@
}

pub open spec fn suggestion_value_matches_rule(observed: &str, expected: &str, same: bool) -> bool {
    same <==> observed@ == expected@
}

pub open spec fn suggestion_runtime_authorized_rule(
    status: SandboxStatus, model: ModelAccess, in_flight: bool,
    runtime: Option<u64>, agent: Option<u64>, allowed: bool,
) -> bool {
    allowed <==> status is Active && model is ChronoaiManaged && !in_flight
        && (runtime matches Some(generation) && agent == Some(generation))
}

pub open spec fn suggestion_expiry_permits_rule(expiry: Option<u64>, now: u64, window: u64, allowed: bool) -> bool {
    allowed <==> (expiry matches Some(seconds) && seconds as int - now as int > window as int)
}

pub open spec fn suggestion_running_rule(observed: Option<u8>, running: u8, allowed: bool) -> bool {
    allowed <==> (observed matches Some(status) && status == running)
}

pub open spec fn suggestion_slot_available_rule(in_flight: usize, available: bool) -> bool {
    !available <==> in_flight >= 2
}

pub open spec fn suggestion_tick_succeeded_rule<T, E>(result: &Option<Result<T, E>>, succeeded: bool) -> bool {
    succeeded <==> ((*result) matches Some(outcome) && outcome is Ok)
}
pub open spec fn suggestion_credential_authorized_rule(
    valid: bool, delivered: bool, scope_floor: u64, current: Option<u64>, authorized: bool,
) -> bool {
    authorized <==> valid && delivered
        && (scope_floor > 0 ==> (current matches Some(generation) && generation > scope_floor))
}
}
