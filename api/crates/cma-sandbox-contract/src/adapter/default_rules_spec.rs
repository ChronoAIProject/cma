use crate::runtime::state::runtime_state_is_running;

verus! {

pub open spec fn provision_route_rule(
    funded: bool, generation: u64, route: ProvisionRoute,
) -> bool {
    if funded {
        route == ProvisionRoute::Funded
    } else if generation == 0 {
        route == ProvisionRoute::MissingGeneration
    } else if generation == 1 {
        route == ProvisionRoute::InitialGeneration
    } else {
        route == ProvisionRoute::LaterGeneration
    }
}

pub open spec fn retained_context_rule(sequence: u64, admitted: bool) -> bool {
    admitted <==> sequence > 0
}


pub open spec fn inspection_route_rule(
    request_handle: &str,
    request_scope: (&str, u64),
    observed_handle: &str,
    observed_scope: (&str, u64),
    state: &[u8],
    has_home: bool,
    route: InspectionRoute,
) -> bool {
    let valid = request_handle@ == observed_handle@
        && request_scope.0@ == observed_scope.0@
        && request_scope.1 == observed_scope.1
        && runtime_state_is_running(state@);
    if !valid {
        route == InspectionRoute::Refuse
    } else if has_home {
        route == InspectionRoute::ReadStatus
    } else {
        route == InspectionRoute::Observation
    }
}


pub open spec fn native_census_port_rule<T>(port: Option<T>, result: Result<T, &'static str>) -> bool {
    match port {
        Some(port) => result matches Ok(selected) && selected == port,
        None => result matches Err(message) && message@ == "native Sandbox census is unavailable"@,
    }
}


pub open spec fn recovery_inspection_error_rule<T>(
    provider_error: Option<T>, result: Result<T, &'static str>,
) -> bool {
    match provider_error {
        Some(error) => result matches Ok(original) && original == error,
        None => result matches Err(message)
            && message@ == "original runtime recovery evidence is incomplete or changed"@,
    }
}

}
