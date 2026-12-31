use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use vstd::string::StringSliceAdditionalSpecFns;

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
pub open spec fn recorded_claims_agree_rule(
    left: (&str, &str, Option<&str>), right: (&str, &str, Option<&str>), result: bool,
) -> bool {
    result <==> (left.0@ == right.0@ && left.1@ == right.1@
        && (left.2 is Some && right.2 is Some ==> left.2.unwrap()@ == right.2.unwrap()@))
}
pub open spec fn historical_home_member_agrees(
    receipt: (Option<&str>, &str, &str), member: (&str, &str, Option<&str>),
) -> bool {
    receipt.0 is Some && receipt.0.unwrap()@ == member.0@ ==>
        member.1@ == receipt.1@ && (member.2 is Some ==> member.2.unwrap()@ == receipt.2@)
}
pub open spec fn historical_home_members_rule(
    receipt: (Option<&str>, &str, &str), observed: &[(&str, &str, Option<&str>)], result: bool,
) -> bool {
    result <==> (forall|i: int| 0 <= i < observed.len()
        ==> historical_home_member_agrees(receipt, #[trigger] observed@[i]))
}
pub open spec fn historical_home_generation_rule(
    receipt: (Option<&str>, &str, u64), runtime: (&str, Option<&str>),
    present: bool, result: Option<u64>,
) -> bool {
    let same_member = receipt.0 is Some && receipt.0.unwrap()@ == runtime.0@
        && (runtime.1 is Some ==> runtime.1.unwrap()@ == receipt.1@);
    match result {
        Some(generation) => present && same_member && generation == receipt.2,
        None => !present || !same_member,
    }
}
pub open spec fn historical_storage_member_rule<'a>(
    primary: Option<Option<&'a str>>, cleanup: Option<Option<&'a str>>, result: Option<&'a str>,
) -> bool {
    match (primary, cleanup) {
        (Some(member), _) | (None, Some(member)) => result == member,
        (None, None) => result is None,
    }
}
pub open spec fn historical_storage_prefix() -> Seq<u8> {
    seq![104u8, 111u8, 109u8, 101u8, 45u8]
}
pub open spec fn historical_storage_reference_rule(
    storage: Option<&[u8]>, member: Option<&[u8]>, result: bool,
) -> bool {
    result <==> (storage is None || member is None
        || storage.unwrap()@ == historical_storage_prefix() + member.unwrap()@)
}
pub open spec fn historical_home_identity_rule<'a>(
    expected: Option<&str>, current: &'a str, result: Option<&'a str>,
) -> bool {
    let matches = expected is None || expected.unwrap()@ == current@;
    if matches { result == Some(current) } else { result is None }
}
pub open spec fn explicit_historical_home_reference_rule(
    reference: &str, receipt_storage: Option<&str>, result: bool,
) -> bool {
    result <==> (receipt_storage is Some && receipt_storage.unwrap()@ == reference@)
}
pub open spec fn native_home_claim_coordinates_rule(
    name: &str, uid: &str, version: &str, member: Option<&str>, result: bool,
) -> bool {
    result <==> (dns_label_rule(name.spec_bytes()) && dns_label_rule(uid.spec_bytes())
        && crate::outbox_claim_metadata::outbox_claim_member_rule(version, true)
        && (member is Some ==> dns_label_rule(member.unwrap().spec_bytes())))
}
pub open spec fn native_home_attachment_coordinates_rule(
    member_uid: &str, pvc_uid: &str, result: bool,
) -> bool {
    result <==> (dns_label_rule(member_uid.spec_bytes()) && dns_label_rule(pvc_uid.spec_bytes()))
}
pub open spec fn canary_pool_matches_rule(canary: Option<Option<(bool, bool)>>, result: bool) -> bool {
    result == (canary.is_none() || canary == Some(Some((true, true))))
}
pub open spec fn cleanup_plan_committed_rule(retained_matches: Option<bool>, result: bool) -> bool {
    result == (retained_matches == Some(true))
}
}
