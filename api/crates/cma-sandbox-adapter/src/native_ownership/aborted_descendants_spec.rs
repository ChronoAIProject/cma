verus! {

pub open spec fn aborted_member_owned_rule(
    observed: &str, owner: Option<&str>, retained_member: Option<&str>, retained_claim: Option<&str>,
) -> bool {
    ||| retained_member.is_some() && retained_member->Some_0@ == observed@
    ||| retained_member.is_none() && owner.is_some()
        && (retained_claim.is_none() || retained_claim->Some_0@ == owner->Some_0@)
}

pub open spec fn aborted_pod_owned_rule(
    sandbox_owner: Option<&str>, retained_member: Option<&str>, deployment: Option<&str>, expected: &str,
) -> bool {
    &&& sandbox_owner.is_some()
    &&& match retained_member {
        Some(uid) => sandbox_owner->Some_0@ == uid@,
        None => deployment.is_some() && deployment->Some_0@ == expected@,
    }
}

pub open spec fn aborted_storage_owned_rule(
    observed: &str, owner: Option<&str>, retained_volume: Option<&str>, retained_member: Option<&str>,
    claim_recorded: bool,
) -> bool {
    ||| retained_volume.is_some() && retained_volume->Some_0@ == observed@
    ||| retained_volume.is_none() && owner.is_some() && (
        (retained_member.is_some() && retained_member->Some_0@ == owner->Some_0@)
        || (retained_member.is_none() && claim_recorded)
    )
}

}
