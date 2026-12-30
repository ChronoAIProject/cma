verus! {

pub open spec fn claim_member_matches_rule(
    observed: ObservedClaimMember<'_>, claim: ClaimMemberIdentity<'_>,
) -> bool {
    let expected_name = match claim.member_name {
        Some(name) => name@,
        None => ""@,
    };
    let exact_member = observed.namespace.is_some() && observed.namespace->Some_0@ == claim.namespace@
        && observed.name@ == expected_name;
    let writable = !observed.terminating
        && observed.uid.is_some() && observed.uid->Some_0@.len() > 0
        && observed.resource_version.is_some() && observed.resource_version->Some_0@.len() > 0;
    let exact_owner = match observed.sole_owner {
        Some(owner) => (owner.api_version@, owner.kind@, owner.name@, owner.uid@, owner.controller)
            == (NATIVE_POOL_API_VERSION@, "SandboxClaim"@, claim.claim_name@, claim.claim_uid@, Some(true)),
        None => false,
    };
    exact_member && writable && exact_owner
}

}
