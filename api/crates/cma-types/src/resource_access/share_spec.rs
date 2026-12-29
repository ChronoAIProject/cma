verus! {
// A selector identifies the resource by the ID of its own kind.
// A missing Agent cannot match any Agent ID. Sandbox scope ignores that field.
pub open spec fn covers_scope(selector: &ResourceSelector, scope: &ResourceScope) -> bool {
    match selector {
        ResourceSelector::Agent { agent_id } => scope.agent_id.is_some()
            && (scope.agent_id->Some_0).0@ == agent_id.0@,
        ResourceSelector::Sandbox { sandbox_id } => scope.sandbox_id.0@ == sandbox_id.0@,
    }
}

pub open spec fn interaction_person_projection(
    owner: &ResourceOwner,
    result: Option<&str>,
) -> bool {
    match owner {
        ResourceOwner::Person { subject } => result.is_some()
            && (result->Some_0)@ == subject.0@,
        ResourceOwner::Organization { .. } => result.is_none(),
    }
}

pub open spec fn interaction_grant_projection(
    share: &ResourceShare,
    valid: bool,
    result: Grant,
) -> bool {
    &&& result.valid == valid
    &&& interaction_person_projection(&share.owner, result.owner)
    &&& match share.selector {
        ResourceSelector::Agent { .. } => result.sandbox.is_none(),
        ResourceSelector::Sandbox { sandbox_id } => result.sandbox.is_some()
            && (result.sandbox->Some_0)@ == sandbox_id.0@,
    }
    &&& result.target@ == share.target_org_id.0@
    &&& result.mode == share.mode
    &&& result.link == share.link.is_some()
    &&& result.revoked == share.revoked_at.is_some()
}
}
