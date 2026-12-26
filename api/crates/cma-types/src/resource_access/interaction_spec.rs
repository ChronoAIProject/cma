verus! {
// A person must issue their own grant. A link names an Agent and has
// no legacy target. A legacy grant needs a nonblank organization.
pub open spec fn share_rule(s: ShareFacts) -> bool {
    &&& s.id_trimmed > 0 && s.owner_trimmed > 0 && s.selector_trimmed > 0
    &&& s.person.is_some() && s.issuer.is_some() && (s.person->Some_0)@ == (s.issuer->Some_0)@
    &&& if s.link_valid.is_none() {
        s.target_trimmed > 0 && (s.mode == ShareMode::View || s.mode == ShareMode::OrgRoles)
    } else {
        s.link_valid == Some(true) && s.target_bytes == 0 && s.agent
            && (s.mode == ShareMode::View || s.mode == ShareMode::ViewWrite)
    }
    &&& 1 <= s.revision <= 9223372036854775807
    &&& s.created.is_some()
    &&& s.revoked.is_none() || ((s.revoked->Some_0).is_some()
        && s.created->Some_0 <= (s.revoked->Some_0)->Some_0)
}

pub open spec fn same_owner(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x@ == y@,
        (None, None) => true,
        _ => false,
    }
}

// Revocation disqualifies the supporting whole-Sandbox grant. A candidate
// may itself be revoked and still pass the structural and scope checks.
pub open spec fn supports(candidate: Grant, sandbox: &str, grant: Grant) -> bool {
    &&& grant.valid && !grant.revoked && grant.mode == ShareMode::OrgRoles
    &&& same_owner(grant.owner, candidate.owner) && grant.target@ == candidate.target@
    &&& grant.sandbox.is_some() && (grant.sandbox->Some_0)@ == sandbox@
}

pub open spec fn safety_rule(candidate: Grant, scope: ScopeFacts,
                             current: Seq<Grant>, result: Result<(), SafetyError>) -> bool {
    if !candidate.valid || !same_owner(candidate.owner, scope.owner) || !scope.covers {
        result == Err(SafetyError::NotFound)
    } else {
        let direct = candidate.link || candidate.mode == ShareMode::View
            || candidate.sandbox.is_some() || scope.isolation == SharingIsolation::IndependentlyIsolated;
        let supported = exists |i: int| 0 <= i < current.len()
            && supports(candidate, scope.sandbox, #[trigger] current[i]);
        if direct || supported { result == Ok(()) }
        else { result == Err(SafetyError::UnsafeInteractiveShare) }
    }
}
}
