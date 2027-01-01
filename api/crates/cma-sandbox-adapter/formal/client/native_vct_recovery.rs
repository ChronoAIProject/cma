use cma_sandbox_adapter::native_vct_recovery_policy::*;
use vstd::prelude::*;

verus! {

pub fn claim_name_must_equal_the_provider_name() {
    let exact = native_recovery_claim_name("claim", "claim");
    let neighbor = native_recovery_claim_name("claim", "neighbor");
    assert(exact && !neighbor); // checks native_recovery_claim_name_rule with native_vct_recovery::claim_name_must_equal_the_provider_name in native_vct_recovery::vct_requires_live_original_claim_and_exact_origin
}

pub fn receipt_keeps_the_legacy_name_until_the_exact_v2_match(
    legacy: Option<String>, observed: &str, v2: String,
) {
    let selected = native_receipt_claim_name(legacy, observed, v2);
    let ghost expected = if observed@ == v2@ { Some(v2) } else { legacy };
    assert(selected == expected); // checks native_receipt_claim_name_rule with native_vct_recovery::receipt_keeps_the_legacy_name_until_the_exact_v2_match in native_vct_recovery::receipt_name_requires_the_exact_v2_match
}

pub fn only_a_live_object_can_establish_recovery() {
    let current = native_recovery_live(Some((7u8, false)));
    let missing = native_recovery_live(None::<(u8, bool)>);
    let deleted = native_recovery_live(Some((7u8, true)));
    assert(current == Some(7u8) && missing.is_none() && deleted.is_none()); // checks native_recovery_live_rule with native_vct_recovery::only_a_live_object_can_establish_recovery in native_vct_recovery::vct_requires_live_original_claim_and_exact_origin
}

pub fn claim_uid_survives_recovery() {
    let exact = native_recovery_uid(Some("original"), "original");
    let replaced = native_recovery_uid(Some("replacement"), "original");
    let missing = native_recovery_uid(None, "original");
    assert(exact && !replaced && !missing); // checks native_recovery_uid_rule with native_vct_recovery::claim_uid_survives_recovery in native_vct_recovery::vct_requires_live_original_claim_and_exact_origin
}

pub fn origin_preserves_the_assigned_sandbox() {
    let assigned = native_recovery_origin(true, "claim", "claim", Some("member"), None);
    let retained = native_recovery_origin(true, "claim", "claim", Some("member"), Some("member"));
    let changed = native_recovery_origin(true, "claim", "claim", Some("other"), Some("member"));
    let missing = native_recovery_origin(true, "claim", "claim", None, Some("member"));
    let replaced = native_recovery_origin(true, "other", "claim", Some("member"), None);
    let new_request = native_recovery_origin(false, "claim", "claim", Some("member"), None);
    assert(assigned && retained && !changed && !missing && !replaced && !new_request); // checks native_recovery_origin_rule with native_vct_recovery::origin_preserves_the_assigned_sandbox in native_vct_recovery::vct_requires_live_original_claim_and_exact_origin
}

pub fn drift_requires_the_volume_check() {
    let valid = native_recovery_spec(Ok::<_, MemberSpecError<u8>>(true));
    let missing = native_recovery_spec(Ok::<_, MemberSpecError<u8>>(false));
    let drift = native_recovery_spec(Err(MemberSpecError::<u8>::Drifted));
    let rejected = native_recovery_spec(Err(MemberSpecError::Refused(7u8)));
    assert(valid == Ok(Some(false)) && missing == Ok(None) && drift == Ok(Some(true)) && rejected == Err(7u8)); // checks native_recovery_spec_rule with native_vct_recovery::drift_requires_the_volume_check in native_vct_recovery::vct_member_and_volume_errors_precede_drift
}

pub fn attachment_error_comes_before_drift() {
    let refused = native_recovery_attachment(true, Err::<u8, u8>(5), 7);
    let changed = native_recovery_attachment(true, Ok(4u8), 7u8);
    let accepted = native_recovery_attachment(false, Ok(4u8), 7u8);
    assert(refused == Err(5u8) && changed == Err(7u8) && accepted == Ok(4u8)); // checks native_recovery_attachment_rule with native_vct_recovery::attachment_error_comes_before_drift in native_vct_recovery::vct_member_and_volume_errors_precede_drift
}

pub fn known_home_keeps_absence_distinct_from_an_identity_conflict() {
    let absent = known_native_home_origin(None::<(u8, bool)>);
    let current = known_native_home_origin(Some((7u8, true)));
    let changed = known_native_home_origin(Some((9u8, false)));
    assert(absent == Ok(None) && current == Ok(Some(7)) && changed == Err(())); // checks known_native_home_origin_rule with native_vct_recovery::known_home_keeps_absence_distinct_from_an_identity_conflict in native_vct_recovery::known_home_origin_and_readiness_keep_original_results
}

pub fn pending_home_does_not_return_its_attachment() {
    let pending = ready_native_attachment(false, 5u8);
    let ready = ready_native_attachment(true, 9u8);
    assert(pending.is_none() && ready == Some(9)); // checks ready_native_attachment_rule with native_vct_recovery::pending_home_does_not_return_its_attachment in native_vct_recovery::known_home_origin_and_readiness_keep_original_results
}

}
