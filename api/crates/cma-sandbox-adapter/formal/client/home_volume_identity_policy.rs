use cma_sandbox_adapter::{
    home_export_job_shape::{ExportShapeField, HomeClaimMode},
    home_snapshot_view_policy::HomeViewMetadata,
    home_volume_identity_policy::*,
};
use vstd::prelude::*;

verus! {

pub fn check_home_controller_label(name: &[u8]) {
    let accepted = home_controller_label_allowed(name);
    assert(!accepted == (name@.len() == 0 || name@.len() > 63 // checks home_controller_label_rule with check_home_controller_label in home_volume_identity::home_controller_keeps_kubernetes_label_shape
        || !home_controller_alphanumeric(name@[0])
        || !home_controller_alphanumeric(name@[name@.len() - 1])
        || exists |i: int| 0 <= i < name@.len() && !home_controller_alphanumeric(#[trigger] name@[i])
            && name@[i] != b'.' && name@[i] != b'_' && name@[i] != b'-'));
    let allowed = home_controller_label_allowed(&[b'A', b'_', b'0']);
    let bad_edge = home_controller_label_allowed(&[b'_', b'A']);
    let too_long = home_controller_label_allowed(&[b'a'; 64]);
    assert(allowed && !bad_edge && !too_long);
}

pub fn check_home_claim_origin(
    uid: &str, label: &str, observed_uid: Option<&str>, observed_label: Option<&str>,
) {
    let accepted = home_claim_origin_matches(uid, label, observed_uid, observed_label);
    assert(!accepted == (observed_uid is None || observed_uid->Some_0@ != uid@ // checks home_claim_origin_rule with check_home_claim_origin in home_volume_identity::home_claim_requires_original_uid_and_request_label
        || observed_label is None || observed_label->Some_0@ != label@));
    proof { reveal_strlit("uid"); reveal_strlit("another"); reveal_strlit("label"); }
    let exact = home_claim_origin_matches("uid", "label", Some("uid"), Some("label"));
    let replaced = home_claim_origin_matches("uid", "label", Some("another"), Some("label"));
    let missing = home_claim_origin_matches("uid", "label", Some("uid"), None);
    assert(exact && !replaced && !missing);
}

pub fn check_home_claim_uid(observed: Option<&str>) {
    let uid = qualified_home_claim_uid(observed);
    assert((uid is None) == (observed is None || observed->Some_0@.len() == 0) // checks home_claim_uid_rule with check_home_claim_uid in home_volume_identity::home_claim_requires_original_uid_and_request_label
        && (uid is Some ==> observed is Some && uid->Some_0@ == observed->Some_0@));
    proof { reveal_strlit("uid"); reveal_strlit(""); }
    let exact = qualified_home_claim_uid(Some("uid"));
    let empty = qualified_home_claim_uid(Some(""));
    assert(exact is Some && empty is None);
}

pub fn check_home_claim_mode(mode: HomeClaimMode) {
    let allowed = home_claim_mode_allowed(mode);
    assert(!allowed == (mode is NativeVctEmpty || mode is NativeVctFullHome)); // checks home_claim_mode_rule with check_home_claim_mode in home_volume_identity::home_claim_keeps_the_legacy_policy
    let legacy = home_claim_mode_allowed(HomeClaimMode::LegacySnapshot);
    let native = home_claim_mode_allowed(HomeClaimMode::NativeVctFullHome);
    assert(legacy && !native);
}

pub fn check_claim_scope() {
    let exact = home_claim_scope_allowed(&[b'n', b's'], &[b'C', b'o', b'n', b't', b'r', b'o', b'l', b'l', b'e', b'r', b'_', b'A', b'.', b'2']);
    let wrong_namespace = home_claim_scope_allowed(&[b'f', b'o', b'r', b'e', b'i', b'g', b'n', b'.', b'n', b's'], &[b'C', b'o', b'n', b't', b'r', b'o', b'l', b'l', b'e', b'r', b'_', b'A', b'.', b'2']);
    let wrong_controller = home_claim_scope_allowed(&[b'n', b's'], &[b'-', b'C', b'o', b'n', b't', b'r', b'o', b'l', b'l', b'e', b'r']);
    assert(exact && !wrong_namespace && !wrong_controller); // checks home_claim_scope_rule with home_volume_identity_policy::check_claim_scope in home_volume_identity::home_controller_keeps_kubernetes_label_shape
}

pub fn check_claim_policy() {
    let legacy = home_claim_policy_allowed(HomeClaimMode::LegacySnapshot, &[b'f', b'a', b's', b't'], &[b's', b'e', b'e', b'd']);
    let empty = home_claim_policy_allowed(HomeClaimMode::NativeVctEmpty, &[b'f', b'a', b's', b't'], &[b's', b'e', b'e', b'd']);
    let full = home_claim_policy_allowed(HomeClaimMode::NativeVctFullHome, &[b'f', b'a', b's', b't'], &[b's', b'e', b'e', b'd']);
    let wrong_storage = home_claim_policy_allowed(HomeClaimMode::LegacySnapshot, &[b'f', b'a', b's', b't', b'.', b's', b't', b'o', b'r', b'a', b'g', b'e'], &[b's', b'e', b'e', b'd']);
    let wrong_template = home_claim_policy_allowed(HomeClaimMode::LegacySnapshot, &[b'f', b'a', b's', b't'], &[b'S', b'e', b'e', b'd']);
    assert(legacy && !empty && !full && !wrong_storage && !wrong_template); // checks home_claim_policy_rule with home_volume_identity_policy::check_claim_policy in home_volume_identity::home_claim_keeps_the_legacy_policy
}

pub fn check_claim_storage(namespace: bool, shape: bool, policy: bool) {
    let matches = home_claim_storage_matches(namespace, shape, policy);
    assert(matches == (namespace && shape && policy)); // checks home_claim_storage_rule with home_volume_identity_policy::check_claim_storage in home_volume_identity::claim_consults_the_typed_request_and_exact_storage
}

pub fn check_claim_identity() {
    proof { reveal_strlit("same"); reveal_strlit("other"); }
    let expected = HomeViewMetadata { namespace: Some("same"), name: Some("same"), controller: Some("same"), owner_count: 0 };
    let observed = HomeViewMetadata { namespace: Some("same"), name: Some("same"), controller: Some("same"), owner_count: 0 };
    let owned = HomeViewMetadata { namespace: Some("same"), name: Some("same"), controller: Some("same"), owner_count: 1 };
    let matched = [ExportShapeField::Count(1)];
    let changed = [ExportShapeField::Count(2)];
    let exact = home_claim_identity_matches(expected, observed, &matched, &matched, Some("same"), Some("same"));
    let wrong_owner = home_claim_identity_matches(expected, owned, &matched, &matched, Some("same"), Some("same"));
    let wrong_request = home_claim_identity_matches(expected, observed, &matched, &changed, Some("same"), Some("same"));
    let wrong_digest = home_claim_identity_matches(expected, observed, &matched, &matched, Some("same"), Some("other"));
    assert(exact && !wrong_owner && !wrong_request && !wrong_digest); // checks home_claim_identity_rule with home_volume_identity_policy::check_claim_identity in home_volume_identity::claim_consults_the_typed_request_and_exact_storage
}

}
