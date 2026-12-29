use vstd::prelude::proof;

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

verus! {

pub open spec fn share_structure(share: &ResourceShare) -> bool {
    let issuer = super::ordinary_subject_spec(&share.issuer_actor);
    let selected = match share.selector {
        ResourceSelector::Agent { agent_id } => agent_id.0@,
        ResourceSelector::Sandbox { sandbox_id } => sandbox_id.0@,
    };
    &&& crate::text::has_non_whitespace(share.id@)
    &&& match share.owner {
        ResourceOwner::Person { subject } => crate::text::has_non_whitespace(subject.0@)
            && issuer.is_some() && (issuer->Some_0).0@ == subject.0@,
        ResourceOwner::Organization { .. } => false,
    }
    &&& crate::text::has_non_whitespace(selected)
    &&& match share.link {
        Some(link) => super::share_links::share_link_valid(&link)
            && vstd::utf8::encode_utf8(share.target_org_id.0@).len() == 0
            && share.selector is Agent && (share.mode is View || share.mode is ViewWrite),
        None => crate::text::has_non_whitespace(share.target_org_id.0@)
            && (share.mode is View || share.mode is OrgRoles),
    }
    &&& 1 <= share.revision <= 9223372036854775807
}

pub open spec fn share_timestamps(share: &ResourceShare, created: Option<u64>, revoked: Option<Option<u64>>) -> bool {
    &&& crate::clock::checked::timestamp(vstd::utf8::encode_utf8(share.created_at@), created)
    &&& match (share.revoked_at, revoked) {
        (None, None) => true,
        (Some(stamp), Some(r)) => crate::clock::checked::timestamp(vstd::utf8::encode_utf8(stamp@), r),
        _ => false,
    }
}

pub open spec fn chronological(created: Option<u64>, revoked: Option<Option<u64>>) -> bool {
    created.is_some() && (revoked.is_none()
        || ((revoked->Some_0).is_some() && (revoked->Some_0)->Some_0 >= created->Some_0))
}

pub open spec fn resource_share_valid(share: &ResourceShare) -> bool {
    share_structure(share) && exists |created: Option<u64>, revoked: Option<Option<u64>>|
        #[trigger] share_timestamps(share, created, revoked) && chronological(created, revoked)
}

pub open spec fn resource_share_validation(share: &ResourceShare, valid: bool) -> bool {
    valid == resource_share_valid(share)
}

pub open spec fn share_grant(share: &ResourceShare, grant: Grant) -> bool {
    &&& resource_share_validation(share, grant.valid)
    &&& interaction_grant_projection(share, grant.valid, grant)
}

pub open spec fn person_matches(owner: &ResourceOwner, other: &ResourceOwner) -> bool {
    match (owner, other) {
        (ResourceOwner::Person { subject: a }, ResourceOwner::Person { subject: b }) =>
            a.0@ == b.0@,
        _ => false,
    }
}

pub open spec fn support_share(candidate: &ResourceShare, scope: &ResourceScope, support: &ResourceShare) -> bool {
    &&& resource_share_validation(support, true)
    &&& person_matches(&candidate.owner, &support.owner)
    &&& support.target_org_id.0@ == candidate.target_org_id.0@
    &&& support.mode is OrgRoles && support.revoked_at.is_none()
    &&& match support.selector {
        ResourceSelector::Sandbox { sandbox_id } => sandbox_id.0@ == scope.sandbox_id.0@,
        _ => false,
    }
}

pub open spec fn safe_interaction_result(candidate: &ResourceShare, scope: &ResourceScope,
    current: Seq<ResourceShare>, result: Result<(), super::AccessError>) -> bool {
    if resource_share_validation(candidate, false)
        || !person_matches(&candidate.owner, &scope.owner)
        || !covers_scope(&candidate.selector, scope)
    {
        result == Err(super::AccessError::NotFound)
    } else if candidate.link.is_some() || candidate.mode is View || candidate.selector is Sandbox
        || scope.sharing_isolation is IndependentlyIsolated
        || (exists |i: int| 0 <= i < current.len()
            && support_share(candidate, scope, &(#[trigger] current[i])))
    {
        result == Ok(())
    } else {
        result == Err(super::AccessError::UnsafeInteractiveShare)
    }
}

}
