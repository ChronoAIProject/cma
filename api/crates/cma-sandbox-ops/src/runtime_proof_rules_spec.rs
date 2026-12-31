verus! {

pub open spec fn runtime_release_status_rule(
    remaining: usize, before_deadline: bool, candidate: Option<&str>,
    request: ReleaseRequest<'_>, result: bool,
) -> bool {
    result <==> match request {
        ReleaseRequest::Use(id) => remaining > 0 && before_deadline
            && (candidate.is_none() || candidate.unwrap()@ == id@),
        ReleaseRequest::FleetExpired => !before_deadline && candidate.is_none(),
        ReleaseRequest::CandidateExpired(id) => remaining > 0 && !before_deadline
            && candidate.is_some() && candidate.unwrap()@ == id@,
    }
}

pub open spec fn runtime_proof_lifetime_rule(result: u64) -> bool {
    result == 5
}

pub closed spec fn runtime_scope_set_valid(scope: &RuntimeProofScope) -> bool {
    vstd::std_specs::hash::hash_set_inv(&scope.live)
}

pub closed spec fn runtime_proof_candidate(scope: &RuntimeProofScope) -> Option<Seq<char>> {
    match scope.candidate {
        Some(id) => Some(id@),
        None => None,
    }
}

pub open spec fn runtime_candidate_identity_rule(scope: &RuntimeProofScope, result: Option<&str>) -> bool {
    match result {
        Some(id) => runtime_proof_candidate(scope) == Some(id@),
        None => runtime_proof_candidate(scope).is_none(),
    }
}

pub closed spec fn runtime_proof_live(scope: &RuntimeProofScope) -> Set<Seq<char>> {
    scope.live.deep_view()
}

pub open spec fn runtime_scope_contains(ids: Seq<String>, start: int, id: Seq<char>) -> bool {
    exists|i: int| start <= i < ids.len() && #[trigger] ids[i]@ == id
}

pub open spec fn fleet_runtime_scope_rule(ids: Vec<String>, scope: &RuntimeProofScope) -> bool {
    runtime_proof_candidate(scope).is_none()
        && forall|id: Seq<char>| #[trigger] runtime_proof_live(scope).contains(id)
            <==> runtime_scope_contains(ids@, 0, id)
}

pub open spec fn candidate_runtime_scope_rule(id: String, present: bool, scope: &RuntimeProofScope) -> bool {
    runtime_proof_candidate(scope) == Some(id@)
        && forall|other: Seq<char>| #[trigger] runtime_proof_live(scope).contains(other)
            <==> (present && other == id@)
}

pub open spec fn runtime_release_capacity_rule(scope: &RuntimeProofScope, result: usize) -> bool {
    (result == 32 && runtime_proof_candidate(scope).is_none())
        || (result == 1 && runtime_proof_candidate(scope).is_some())
}

pub open spec fn runtime_scope_protects_rule(scope: &RuntimeProofScope, id: &str, result: bool) -> bool {
    result <==> runtime_proof_live(scope).contains(id@)
}
}
