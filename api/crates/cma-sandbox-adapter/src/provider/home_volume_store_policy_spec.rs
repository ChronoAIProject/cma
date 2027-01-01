verus! {

pub open spec fn home_scope_rule(
    mode: HomeClaimMode,
    recorded: Option<&str>,
    configured: &str,
    result: HomeScopeDecision,
) -> bool {
    if !(mode is LegacySnapshot) {
        result is Native
    } else if recorded is Some && recorded->Some_0@ != configured@ {
        result is Foreign
    } else {
        result is Direct
    }
}

pub open spec fn home_template_rule(
    recorded: &str,
    observed: Option<&str>,
    deleting: bool,
    seed: Option<&str>,
    ready: Option<bool>,
    qualified: bool,
) -> bool {
    qualified == (observed is Some && observed->Some_0@ == recorded@
        && !deleting && seed is Some && seed->Some_0@ == "1"@ && ready == Some(true))
}

pub open spec fn home_allocation_observation_rule<T>(
    ordinary: Option<T>,
    adopted: Option<T>,
    result: HomeAllocationObservation<T>,
) -> bool {
    &&& (result is Absent) == (ordinary is None && adopted is None)
    &&& (result is Conflicting) == (ordinary is Some && adopted is Some)
    &&& match result {
        HomeAllocationObservation::Present(row) =>
            (ordinary == Some(row) && adopted is None)
            || (adopted == Some(row) && ordinary is None),
        _ => true,
    }
}


pub open spec fn home_claim_release_rule(
    version: Option<&str>,
    deleting: bool,
    result: HomeClaimRelease,
) -> bool {
    if version is None || version->Some_0@.len() == 0 {
        result is MissingVersion
    } else if deleting {
        result is Observe
    } else {
        match result {
            HomeClaimRelease::Delete { version: actual } => actual@ == version->Some_0@,
            _ => false,
        }
    }
}

pub open spec fn home_provider_status_rule(status: Option<u16>, rejected: Option<u16>) -> bool {
    if status == Some(400) || status == Some(401) || status == Some(403) || status == Some(422) {
        rejected == status
    } else {
        rejected is None
    }
}

}
