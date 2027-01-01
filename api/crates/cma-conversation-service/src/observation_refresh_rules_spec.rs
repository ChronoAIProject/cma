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


pub open spec fn observation_retained_lane_rule(
    original: ObservationToken,
    selected: ObservationToken,
    current: Option<bool>,
    result: ObservationLaneAdmission,
) -> bool {
    let exact = same_observation_token(original, selected);
    match result {
        ObservationLaneAdmission::Refused => !exact || current == Some(false),
        ObservationLaneAdmission::InspectCurrent => exact && current is None,
        ObservationLaneAdmission::Current => exact && current == Some(true),
    }
}

}
