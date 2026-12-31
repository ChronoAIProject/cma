verus! {
pub open spec fn cleanup_claim_matches_rule(original_name: &str, original_uid: &str, original_member: Option<&str>, name: &str, uid: &str, member: Option<&str>, result: bool) -> bool {
    result == (original_name@ == name@ && original_uid@ == uid@
        && (original_member.is_none() || (member.is_some() && original_member.unwrap()@ == member.unwrap()@)))
}
pub open spec fn cleanup_member_matches_rule(original_uid: &str, original_pvc: Option<&str>, uid: &str, pvc: Option<&str>, result: bool) -> bool {
    result == (original_uid@ == uid@ && (original_pvc.is_none() || (pvc.is_some() && original_pvc.unwrap()@ == pvc.unwrap()@)))
}
pub open spec fn cleanup_claim_retained_rule(
    original: Option<(&str, &str, Option<&str>)>,
    observed: Option<(&str, &str, Option<&str>)>,
    result: bool,
) -> bool {
    match (original, observed) {
        (None, _) => result,
        (Some(_), None) => !result,
        (Some(_), Some(_)) => cleanup_claim_matches_rule(
            original.unwrap().0, original.unwrap().1, original.unwrap().2,
            observed.unwrap().0, observed.unwrap().1, observed.unwrap().2, result,
        ),
    }
}
pub open spec fn cleanup_member_extends(
    original: (&str, &str, Option<&str>), observed: (&str, &str, Option<&str>),
) -> bool {
    original.0@ == observed.0@
        && cleanup_member_matches_rule(original.1, original.2, observed.1, observed.2, true)
}
pub open spec fn cleanup_member_present(
    member: (&str, &str, Option<&str>), observed: Seq<(&str, &str, Option<&str>)>,
) -> bool {
    exists|index: int| 0 <= index < observed.len()
        && cleanup_member_extends(member, #[trigger] observed[index])
}
pub open spec fn cleanup_member_present_rule(
    member: (&str, &str, Option<&str>),
    observed: &[(&str, &str, Option<&str>)],
    result: bool,
) -> bool {
    result <==> cleanup_member_present(member, observed@)
}
pub open spec fn cleanup_members_retained_rule(
    original: &[(&str, &str, Option<&str>)],
    observed: &[(&str, &str, Option<&str>)],
    result: bool,
) -> bool {
    result <==> (forall|index: int| 0 <= index < original.len()
        ==> cleanup_member_present(#[trigger] original@[index], observed@))
}
pub open spec fn grouped_home_release_rule(count: usize, dispatched: bool, result: bool) -> bool {
    result == (count > 1 || dispatched)
}
pub open spec fn canary_pool_matches_rule(canary: Option<Option<(bool, bool)>>, result: bool) -> bool {
    result == (canary.is_none() || canary == Some(Some((true, true))))
}
pub open spec fn cleanup_plan_committed_rule(retained_matches: Option<bool>, result: bool) -> bool {
    result == (retained_matches == Some(true))
}
}
