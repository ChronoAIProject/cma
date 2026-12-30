verus! {
pub open spec fn github_connection_matches_rule(service: &str, admitted: &str, route: &str, result: bool) -> bool {
    result == (service@ == "api-github"@ && admitted@ == route@)
}
pub open spec fn repository_scope_matches_rule(admitted: Option<RepositoryBinding>, route: Option<RepositoryBinding>, result: bool) -> bool {
    result == ((admitted.is_none() && route.is_none()) || (admitted.is_some() && route.is_some()
        && admitted.unwrap().repository@ == route.unwrap().repository@ && admitted.unwrap().public == route.unwrap().public))
}
pub open spec fn credential_route_allowed_rule(managed: bool, route_valid: Option<bool>, result: bool) -> bool {
    result == (route_valid.is_none() || managed && route_valid == Some(true))
}
pub open spec fn material_digest_matches_rule(expected: &str, observed: &str, result: bool) -> bool {
    result == (expected@ == observed@)
}
pub open spec fn material_owner_rule(observed_sandbox: &str, sandbox: &str, observed_owner: &str, owner: &str, source_matches: bool, result: bool) -> bool {
    result == (observed_sandbox@ == sandbox@ && observed_owner@ == owner@ && source_matches)
}
pub open spec fn replayed_material_rule(prepared: bool, original_fence: u64, admitted_fence: u64, authority_generation: u64, intent_generation: u64, issued: &str, created: &str, expires: Option<u64>, now: u64, result: bool) -> bool {
    result == (prepared && original_fence == admitted_fence && authority_generation == intent_generation && issued@ == created@
        && expires.is_some() && expires.unwrap() > now)
}
pub open spec fn issuer_retryable_status_rule(status: u16, result: bool) -> bool {
    result == (status == 429 || status >= 500)
}
pub open spec fn legacy_retirement_scope_rule(admitted: Option<u64>, baseline: Option<u64>, result: bool) -> bool {
    result == (admitted == None && baseline != None)
}
pub open spec fn retirement_observation_current_rule(scope_matches: bool, observed: Option<u64>, baseline: Option<u64>, result: bool) -> bool {
    result == (scope_matches && (baseline.is_none() || (observed.is_some() && observed.unwrap() >= baseline.unwrap())))
}
pub open spec fn retirement_verdict_rule(unchanged: bool, replaceable: bool, legacy: bool, result: RetirementVerdict) -> bool {
    (result is Admitted <==> unchanged)
        && (result is Replaced <==> !unchanged && replaceable)
        && (result is RenewObserved <==> !unchanged && !replaceable && legacy)
        && (result is RenewAdmitted <==> !unchanged && !replaceable && !legacy)
}
pub open spec fn issuance_resume_rule(owned: bool, unknown: bool, admitted: bool, retained: u64, requested: u64, published: u64, same_operation: bool, result: IssuanceResume) -> bool {
    let observing = owned && unknown && !admitted;
    let blocked = owned && unknown && admitted && retained >= requested;
    let resumable = owned && !observing && !blocked;
    match result {
        IssuanceResume::Foreign => !owned,
        IssuanceResume::Observe => observing,
        IssuanceResume::Uncertain => blocked || (resumable && ((retained == requested && admitted && !same_operation) || (retained != requested && retained > published))),
        IssuanceResume::Replay => resumable && retained == requested && (!admitted || same_operation),
        IssuanceResume::New => resumable && retained != requested && retained <= published,
    }
}
pub open spec fn issuance_scope_current_rule(issued: u64, floor: u64, scope_matches: bool, result: bool) -> bool {
    result == (issued > floor && scope_matches)
}
}
