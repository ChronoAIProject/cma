use cma_sandbox_ops::home_retirement_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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
pub fn check_cleanup_claim_retained_rule(name: &str, uid: &str, member: &str) {
    let original = Some((name, uid, Some(member)));
    let exact = cleanup_claim_retained(original, original);
    let missing = cleanup_claim_retained(original, None);
    let newly_observed = cleanup_claim_retained(None, original);
    assert(exact && !missing && newly_observed); // checks cleanup_claim_retained_rule with check_cleanup_claim_retained_rule in outbox_home::cleanup_retains_original_claim_and_all_members
}
pub fn check_cleanup_member_present_rule(
    member: (&str, &str, Option<&str>), observed: &[(&str, &str, Option<&str>)],
) {
    let found = cleanup_member_present_in(member, observed);
    let missing = cleanup_member_present_in(("member", "uid", None), &[("other", "uid", None)]);
    let learned = cleanup_member_present_in(("member", "uid", None), &[("member", "uid", Some("pvc"))]);
    let ghost exact = exists|i: int| 0 <= i < observed@.len()
        && (#[trigger] observed@[i]).0@ == member.0@ && observed@[i].1@ == member.1@
        && (member.2 is None || (observed@[i].2 is Some && member.2.unwrap()@ == observed@[i].2.unwrap()@));
    assert((found <==> exact) && !missing && learned); // checks cleanup_member_present_rule with check_cleanup_member_present_rule in outbox_home::cleanup_retains_original_claim_and_all_members
}
pub fn check_cleanup_members_retained_rule() {
    let original = [("first", "one", None), ("second", "two", Some("pvc"))];
    let reordered = [("second", "two", Some("pvc")), ("first", "one", Some("new"))];
    let complete = cleanup_members_retained(&original, &reordered);
    let incomplete = cleanup_members_retained(&original, &[("first", "one", None)]);
    assert(complete && !incomplete); // checks cleanup_members_retained_rule with check_cleanup_members_retained_rule in outbox_home::cleanup_retains_original_claim_and_all_members
}
pub fn check_recorded_claims_agree_rule(left: (&str, &str, Option<&str>), right: (&str, &str, Option<&str>)) {
    let actual = recorded_claims_agree(left, right);
    let partial = ("claim", "uid", None);
    let full = ("claim", "uid", Some("member"));
    let learned = recorded_claims_agree(partial, full);
    let older = recorded_claims_agree(full, partial);
    let conflict = recorded_claims_agree(full, ("claim", "uid", Some("foreign")));
    assert((actual ==> left.0@ == right.0@ && left.1@ == right.1@) && learned && older && !conflict); // checks recorded_claims_agree_rule with check_recorded_claims_agree_rule in outbox_home::historical_native_home_keeps_recorded_identities
}
pub fn check_historical_home_members_rule() {
    let receipt = (Some("member"), "uid", "pvc");
    let exact = historical_home_members_agree(receipt, &[("member", "uid", None)]);
    let other = historical_home_members_agree(receipt, &[("other", "foreign", Some("other-pvc"))]);
    let conflict = historical_home_members_agree(receipt, &[("member", "uid", None), ("member", "uid", Some("foreign"))]);
    assert(exact && other && !conflict); // checks historical_home_members_rule with check_historical_home_members_rule in outbox_home::historical_native_home_keeps_recorded_identities
}
pub fn check_historical_home_generation_rule(
    receipt: (Option<&str>, &str, u64), runtime: (&str, Option<&str>), present: bool,
) {
    let target = historical_home_generation_target(receipt, runtime, present);
    let original = (Some("member"), "uid", 9);
    let exact = historical_home_generation_target(original, ("member", Some("uid")), true);
    let legacy = historical_home_generation_target(original, ("member", None), true);
    let replaced = historical_home_generation_target(original, ("member", Some("other")), true);
    let missing = historical_home_generation_target(original, ("member", Some("uid")), false);
    let ghost expected = present && receipt.0 is Some && receipt.0.unwrap()@ == runtime.0@
        && (runtime.1 is Some ==> runtime.1.unwrap()@ == receipt.1@);
    assert(target == if expected { Some(receipt.2) } else { None } && exact == Some(9) && legacy == Some(9) && replaced is None && missing is None); // checks historical_home_generation_rule with check_historical_home_generation_rule in outbox_home::historical_generation_checks_the_original_runtime
}
pub fn check_historical_storage_member_rule<'a>(
    primary: Option<Option<&'a str>>, cleanup: Option<Option<&'a str>>,
) {
    let observed = historical_storage_member(primary, cleanup);
    let suppressed = historical_storage_member(Some(None), Some(Some("cleanup")));
    let fallback = historical_storage_member(None, Some(Some("cleanup")));
    let primary_wins = historical_storage_member(Some(Some("primary")), Some(Some("cleanup")));
    assert((primary is Some ==> observed == primary.unwrap()) && suppressed is None && fallback == Some("cleanup") && primary_wins == Some("primary")); // checks historical_storage_member_rule with check_historical_storage_member_rule in outbox_home::historical_storage_keeps_the_primary_claim_and_exact_reference
}
pub fn check_historical_storage_reference_rule(storage: &[u8], member: &[u8]) {
    let matches = historical_storage_reference_matches(Some(storage), Some(member));
    let expected: &[u8] = &[b'h', b'o', b'm', b'e', b'-', b'a'];
    let other: &[u8] = &[b'h', b'o', b'm', b'e', b'-', b'b'];
    let prefix: &[u8] = &[b'h', b'o', b'm', b'e', b'-'];
    let name: &[u8] = &[b'a'];
    proof {
        assert(expected@ =~= seq![104u8, 111u8, 109u8, 101u8, 45u8] + name@);
    }
    let exact = historical_storage_reference_matches(Some(expected), Some(name));
    let foreign = historical_storage_reference_matches(Some(other), Some(name));
    let prefix_only = historical_storage_reference_matches(Some(prefix), Some(name));
    let without_member = historical_storage_reference_matches(Some(b"name"), None);
    assert((matches <==> storage@ == seq![104u8, 111u8, 109u8, 101u8, 45u8] + member@) && exact && !foreign && !prefix_only && without_member); // checks historical_storage_reference_rule with check_historical_storage_reference_rule in outbox_home::historical_storage_keeps_the_primary_claim_and_exact_reference
}
pub fn check_historical_home_identity_rule(expected: Option<&str>, current: &str) {
    let exact = historical_home_identity(Some("home"), "home");
    let first = historical_home_identity(None, "first");
    let foreign = historical_home_identity(Some("home"), "other");
    let result = historical_home_identity(expected, current);
    let ghost agree = expected is None || expected.unwrap()@ == current@;
    assert((result == if agree { Some(current) } else { None }) && exact == Some("home") && first == Some("first") && foreign is None); // checks historical_home_identity_rule with check_historical_home_identity_rule in outbox_home::historical_home_copies_and_explicit_reference_must_agree
}
pub fn check_explicit_historical_home_reference_rule(reference: &str, storage: Option<&str>) {
    let exact = explicit_historical_home_reference_matches("home", Some("home"));
    let foreign = explicit_historical_home_reference_matches("home", Some("foreign"));
    let missing = explicit_historical_home_reference_matches("home", None);
    let result = explicit_historical_home_reference_matches(reference, storage);
    assert(exact && !foreign && !missing && (result <==> (storage is Some && storage.unwrap()@ == reference@))); // checks explicit_historical_home_reference_rule with check_explicit_historical_home_reference_rule in outbox_home::historical_home_copies_and_explicit_reference_must_agree
}
spec fn expected_native_label(bytes: Seq<u8>) -> bool {
    0 < bytes.len() < 64 && bytes[0] != b'-' && bytes[bytes.len() - 1] != b'-'
        && forall|i: int| 0 <= i < bytes.len() ==> (b'a' <= #[trigger] bytes[i] <= b'z'
            || b'0' <= bytes[i] <= b'9' || bytes[i] == b'-')
}
spec fn expected_resource_version(version: &str) -> bool {
    let chars = version@;
    &&& exists|i: int| 0 <= i < chars.len() && !(#[trigger] chars[i]).is_whitespace()
    &&& forall|i: int| 0 <= i < chars.len()
        ==> ((#[trigger] chars[i]) as u32) >= 32 && !(127 <= (chars[i] as u32) < 160)
}
pub fn check_native_home_claim_coordinates_rule(name: &str, uid: &str, version: &str, member: Option<&str>) {
    let qualified = native_home_claim_coordinates(name, uid, version, member);
    let ghost expected = expected_native_label(name.spec_bytes()) && expected_native_label(uid.spec_bytes())
        && expected_resource_version(version)
        && (member is Some ==> expected_native_label(member.unwrap().spec_bytes()));
    assert(qualified <==> expected); // checks native_home_claim_coordinates_rule with check_native_home_claim_coordinates_rule in outbox_home::native_home_coordinates_keep_their_original_grammars
}
pub fn check_native_home_attachment_coordinates_rule(member_uid: &str, pvc_uid: &str) {
    let qualified = native_home_attachment_coordinates(member_uid, pvc_uid);
    assert(qualified <==> (expected_native_label(member_uid.spec_bytes()) && expected_native_label(pvc_uid.spec_bytes()))); // checks native_home_attachment_coordinates_rule with check_native_home_attachment_coordinates_rule in outbox_home::native_home_coordinates_keep_their_original_grammars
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
