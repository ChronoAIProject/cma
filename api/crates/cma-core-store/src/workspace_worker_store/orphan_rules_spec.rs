verus! {

pub open spec fn orphan_reason_matches(owner: &str, parent_owner: Option<&str>, reason: Option<&str>) -> bool {
    &&& (reason.is_none() <==> (parent_owner.is_some() && parent_owner.unwrap()@ == owner@))
    &&& (parent_owner.is_none() ==> reason.is_some() && reason.unwrap()@ == "missing_parent"@)
    &&& (parent_owner.is_some() && parent_owner.unwrap()@ != owner@
        ==> reason.is_some() && reason.unwrap()@ == "owner_mismatch"@)
}

pub open spec fn orphan_revision_succeeds(revision: i64, next: Option<i64>) -> bool {
    &&& (next.is_none() <==> revision == i64::MAX)
    &&& (next.is_some() ==> next.unwrap() as int == revision as int + 1)
}

pub open spec fn one_orphan_deferral(modified: u64, applied: bool) -> bool {
    applied <==> modified == 1
}

}
