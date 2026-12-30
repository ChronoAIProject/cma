verus! {

impl RuntimeProofScope {
    #[verifier::type_invariant]
    spec fn lawful_inventory(self) -> bool {
        hash_set_inv(&self.live)
    }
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
