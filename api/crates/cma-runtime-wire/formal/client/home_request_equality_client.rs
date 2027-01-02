use cma_runtime_wire::home_request_equality::same_volume_request;
use cma_runtime_wire::home_volume::{home_volume_identifier_text, home_volume_validation, volume_identifier_rule, volume_scope_text, HomeVolumePolicy, HomeVolumeRequest, HomeVolumeScope};
use vstd::prelude::*;

verus! {

pub fn check_scope(scope: &HomeVolumeScope) {
    let value = scope.as_str();
    assert(value@ == volume_scope_text(scope)); // checks volume_scope_view with check_scope in home_request_equality::keeps_provider_and_every_retained_identity_field
}

pub fn check_volume_request(a: &HomeVolumeRequest, b: &HomeVolumeRequest) {
    let same = same_volume_request(a, b);
    let ghost different_scope = match (&a.scope, &b.scope) {
        (Some(l), Some(r)) => volume_scope_text(l) != volume_scope_text(r),
        (None, None) => false,
        _ => true,
    };
    let ghost different = a.volume_id@ != b.volume_id@ || a.sandbox_id@ != b.sandbox_id@
        || a.policy.mode != b.policy.mode || a.policy.storage_class@ != b.policy.storage_class@
        || a.policy.capacity_gib != b.policy.capacity_gib
        || a.policy.template_name@ != b.policy.template_name@
        || a.policy.template_generation@ != b.policy.template_generation@ || different_scope;
    assert(same == !different); // checks volume_request_equal with check_volume_request in home_request_equality::keeps_provider_and_every_retained_identity_field
}


pub fn check_home_volume_validation(policy: &HomeVolumePolicy, good: &str, invalid_scope: &HomeVolumeScope)
    requires
        policy.mode is LegacySnapshot,
        home_volume_identifier_text(policy.storage_class@),
        home_volume_identifier_text(policy.template_name@),
        home_volume_identifier_text(policy.template_generation@),
        1 <= policy.capacity_gib <= 1_024,
        volume_identifier_rule(good),
        !cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_sha256_rule(vstd::utf8::encode_utf8(volume_scope_text(invalid_scope))),
{
    proof { reveal_strlit(""); }
    let valid = home_volume_validation(policy, Some((good, good, None)));
    let bad_scope = home_volume_validation(policy, Some(("", "", Some(invalid_scope))));
    let bad_lineage = home_volume_validation(policy, Some((good, "", None)));
    let ghost capacity = policy.capacity_gib;
    assert(valid is None && (bad_scope matches Some(detail) && detail@ == "home provider scope is invalid"@) && (bad_lineage matches Some(detail) && detail@ == "home allocation lineage is invalid"@) && capacity <= 1_024); // checks home_volume_validation_result with home_request_equality_client::check_home_volume_validation in home_request_equality::home_request_refuses_policy_scope_and_lineage_in_order
}

pub fn check_home_native_layout(legacy: &HomeVolumePolicy, empty: &HomeVolumePolicy, full: &HomeVolumePolicy)
    requires legacy.mode is LegacySnapshot, empty.mode is NativeVctEmptyV1, full.mode is NativeVctFullHomeV2,
{
    let a = legacy.is_native_vct();
    let b = empty.is_native_vct();
    let c = full.is_native_vct();
    assert(!a && b && c); // checks home_native_layout_result with home_request_equality_client::check_home_native_layout in home_request_equality::both_native_modes_keep_controller_storage
}

}
