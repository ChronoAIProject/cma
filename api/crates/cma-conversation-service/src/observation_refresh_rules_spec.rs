verus! {

pub open spec fn same_observation_token(original: ObservationToken, returned: ObservationToken) -> bool {
    original.0@ == returned.0@ && original.1@ == returned.1@
        && original.2@ == returned.2@ && original.3 == returned.3
}

pub open spec fn observation_refresh_rule(
    original: ObservationToken,
    returned: ObservationToken,
    window: Ordering,
    renewed: Option<bool>,
    result: &ObservationRefresh,
) -> bool {
    let eligible = same_observation_token(original, returned) && window is Less;
    match result {
        ObservationRefresh::Revoke => !eligible || renewed == Some(false),
        ObservationRefresh::Renew => eligible && renewed is None,
        ObservationRefresh::InspectSnapshot => eligible && renewed == Some(true),
    }
}

}
