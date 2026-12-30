verus! {
pub open spec fn cleanup_claim_matches_rule(original_name: &str, original_uid: &str, original_member: Option<&str>, name: &str, uid: &str, member: Option<&str>, result: bool) -> bool {
    result == (original_name@ == name@ && original_uid@ == uid@
        && (original_member.is_none() || (member.is_some() && original_member.unwrap()@ == member.unwrap()@)))
}
pub open spec fn cleanup_member_matches_rule(original_uid: &str, original_pvc: Option<&str>, uid: &str, pvc: Option<&str>, result: bool) -> bool {
    result == (original_uid@ == uid@ && (original_pvc.is_none() || (pvc.is_some() && original_pvc.unwrap()@ == pvc.unwrap()@)))
}
pub open spec fn grouped_home_release_rule(count: usize, dispatched: bool, result: bool) -> bool {
    result == (count > 1 || dispatched)
}
pub open spec fn canary_pool_matches_rule(canary: Option<Option<(bool, bool)>>, result: bool) -> bool {
    result == (canary.is_none() || canary == Some(Some((true, true))))
}
pub open spec fn cleanup_plan_committed_rule(retained_matches: Option<bool>, result: bool) -> bool {
    !result == (retained_matches.is_none() || retained_matches == Some(false))
}
}
