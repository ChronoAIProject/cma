verus! {

pub open spec fn provider_bot_owner_rule(
    owner: &ResourceOwner, kind: Option<&str>, organization: Option<&str>,
    permitted: Option<bool>, accepted: bool,
) -> bool {
    let personal = owner is Person && (kind matches Some(name) && name@ == "personal"@);
    let own_organization = owner matches ResourceOwner::Organization { subject }
        && (kind matches Some(name) && name@ == "org"@)
        && (organization matches Some(observed) && observed@ == subject.0@);
    accepted <==> (personal || (own_organization && permitted != Some(false)))
}

}
