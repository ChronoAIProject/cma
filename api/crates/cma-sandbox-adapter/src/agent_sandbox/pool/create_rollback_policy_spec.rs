verus! {

pub open spec fn claim_rollback_members_prefix(
    members: Seq<(&str, &str)>, name: &str, uid: Option<&str>, end: int,
) -> bool {
    exists|i: int| 0 <= i < end && {
        let member = #[trigger] members[i];
        member.0@ == name@ && match uid {
            Some(uid) => member.1@ == uid@,
            None => true,
        }
    }
}

pub open spec fn claim_rollback_members_rule(
    members: Seq<(&str, &str)>, name: &str, uid: Option<&str>, result: bool,
) -> bool {
    result <==> claim_rollback_members_prefix(members, name, uid, members.len() as int)
}

pub open spec fn claim_rollback_owners_prefix(owners: Seq<(&str, &str)>, claim: &str, end: int) -> bool {
    exists|i: int| 0 <= i < end && {
        let owner = #[trigger] owners[i];
        owner.0@ == "SandboxClaim"@ && owner.1@ == claim@
    }
}

pub open spec fn claim_rollback_owners_rule(owners: Seq<(&str, &str)>, claim: &str, result: bool) -> bool {
    result <==> claim_rollback_owners_prefix(owners, claim, owners.len() as int)
}

pub open spec fn claim_rollback_matches_rule(observed: &str, expected: &str, result: bool) -> bool {
    result == (observed@ == expected@)
}

pub open spec fn claim_rollback_owner_rule(kind: &str, name: &str, claim: &str, result: bool) -> bool {
    result == (kind@ == "SandboxClaim"@ && name@ == claim@)
}

pub open spec fn claim_rollback_blocks_rule(
    namespace: Option<&str>, expected: &str, name: &str, claim: &str, recorded_member: bool, owned: bool, result: bool,
) -> bool {
    result == !(match namespace { Some(value) => value@ == expected@, None => false }
        && name@ != claim@ && !recorded_member && !owned)
}

pub open spec fn claim_rollback_refusal_rule(object: bool, recorded: bool, runtime: bool, result: bool) -> bool {
    result == !(object || recorded || runtime)
}

pub open spec fn claim_rollback_subject_rule(observed: (&str, u64), original: (&str, u64), result: bool) -> bool {
    result == (observed.0@ == original.0@ && observed.1 == original.1)
}

}
