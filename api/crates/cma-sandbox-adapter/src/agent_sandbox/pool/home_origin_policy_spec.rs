verus! {

pub open spec fn home_origin_coordinates_rule(
    observed: &HomeOriginCoordinates<'_>,
    expected: (&str, &str, &str, &str, &str),
    result: bool,
) -> bool {
    result <==> observed.pool_digest@ == expected.2@
        && observed.pool_name@ == expected.3@
        && observed.template_name@ == expected.4@
        && observed.resource_version@.len() > 0
        && (observed.claim_name@ == expected.0@ || observed.claim_name@ == expected.1@)
}

pub open spec fn home_origin_authority_rule(
    request: bool, coordinates: bool, claim_uid: bool, member_uid: bool, pvc_uid: bool,
    result: bool,
) -> bool {
    result <==> (request && coordinates) && (claim_uid && member_uid && pvc_uid)
}

}
