verus! {

pub open spec fn covered_pause_generation_rule(generation: u64, observed: Option<u64>, result: Option<u64>) -> bool {
    let valid = observed.is_some() && generation > 0 && generation <= observed.unwrap();
    &&& valid ==> result == observed
    &&& !valid ==> result.is_none()
}

pub open spec fn inspection_refusal_reportable_rule(reason: OwnershipFailureReason, result: bool) -> bool {
    result <==> !(reason is AuthorityLost)
}

pub open spec fn staged_inspection_matches_rule(runtime: &str, recorded: &str, before_expiry: bool, result: bool) -> bool {
    result <==> runtime@ == recorded@ && before_expiry
}

pub open spec fn current_header_route_rule(observed: Option<bool>, result: HeaderRoute) -> bool {
    &&& (result is Absent) == observed.is_none()
    &&& (result is Revoked) == (observed == Some(false))
    &&& (result is Current) == (observed == Some(true))
}

}
