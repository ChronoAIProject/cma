use cma_sandbox_ops::home_retirement_rules::*;

verus! {
pub fn check_cleanup_claim_matches_rule(original: &str, observed: &str, original_member: Option<&str>, member: Option<&str>) {
    let result = cleanup_claim_matches("claim", original, original_member, "claim", observed, member);
    assert(result ==> original@ == observed@ && (original_member.is_none() || (member.is_some() && original_member.unwrap()@ == member.unwrap()@)));
    let result = cleanup_claim_matches("claim", "uid", None, "claim", "uid", Some("member"));
    assert(result);
    let result = cleanup_claim_matches("claim", "uid", Some("member"), "claim", "uid", Some("replacement"));
    assert(!result); // checks cleanup_claim_matches_rule with check_cleanup_claim_matches_rule in home_retirement::cleanup_claim_matches_rule
}
pub fn check_cleanup_member_matches_rule(original: &str, observed: &str, original_pvc: Option<&str>, pvc: Option<&str>) {
    let result = cleanup_member_matches(original, original_pvc, observed, pvc);
    assert(result ==> original@ == observed@ && (original_pvc.is_none() || (pvc.is_some() && original_pvc.unwrap()@ == pvc.unwrap()@)));
    let result = cleanup_member_matches("uid", None, "uid", Some("pvc"));
    assert(result);
    let result = cleanup_member_matches("uid", Some("pvc"), "uid", Some("replacement"));
    assert(!result); // checks cleanup_member_matches_rule with check_cleanup_member_matches_rule in home_retirement::cleanup_member_matches_rule
}
pub fn check_grouped_home_release_rule(count: usize, dispatched: bool) {
    let result = grouped_home_release(count, dispatched);
    assert(result ==> count > 1 || dispatched);
    let result = grouped_home_release(2, false);
    assert(result);
    let result = grouped_home_release(1, true);
    assert(result);
    let result = grouped_home_release(1, false);
    assert(!result); // checks grouped_home_release_rule with check_grouped_home_release_rule in home_retirement::grouped_home_release_rule
}
pub fn check_canary_pool_matches_rule(canary: Option<Option<(bool, bool)>>) {
    let result = canary_pool_matches(canary);
    assert(result && canary.is_some() ==> canary == Some(Some((true, true))));
    let ordinary = canary_pool_matches(None);
    assert(ordinary);
    let accepted = canary_pool_matches(Some(Some((true, true))));
    assert(accepted);
    let refused = canary_pool_matches(Some(Some((false, true))));
    assert(!refused); // checks canary_pool_matches_rule with check_canary_pool_matches_rule in home_retirement::canary_pool_matches_rule
}
pub fn check_cleanup_plan_committed_rule(retained: Option<bool>) {
    let result = cleanup_plan_committed(retained);
    assert(result ==> retained == Some(true));
    let committed = cleanup_plan_committed(Some(true));
    assert(committed);
    let changed = cleanup_plan_committed(Some(false));
    assert(!changed);
    let missing = cleanup_plan_committed(None);
    assert(!missing); // checks cleanup_plan_committed_rule with check_cleanup_plan_committed_rule in home_retirement::cleanup_plan_committed_rule
}
}
