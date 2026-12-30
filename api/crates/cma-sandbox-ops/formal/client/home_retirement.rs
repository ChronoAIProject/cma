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
}
