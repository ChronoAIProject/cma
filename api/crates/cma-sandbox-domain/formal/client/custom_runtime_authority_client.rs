use cma_sandbox_domain::custom_runtime_authority::*;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::resource_access::has_non_whitespace;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_effective_image<'a>(custom: &'a str, original: &'a str) {
    let managed = effective_image(true, Some(custom), Some(original));
    let recorded = effective_image(false, Some(custom), Some(original));
    let profile = effective_image(false, None, Some(original));
    assert(managed is None && recorded == Some(custom) && profile == Some(original)); // checks effective_image_rule with custom_runtime_authority_client::check_effective_image in custom_runtime_authority_cases::custom_image_fallback_keeps_its_authority_order
}

pub fn check_binding_image<'a>(bound: &'a str, machine: &'a str, effective: &'a str, profile: &'a str) {
    let held = binding_image(true, Some(bound), Some(machine), Some(effective), Some(profile));
    let triggered = binding_image(true, None, Some(machine), Some(effective), Some(profile));
    let managed = binding_image(true, None, None, Some(effective), Some(profile));
    let absent = binding_image(false, Some(bound), Some(machine), None, Some(profile));
    let installed = binding_image(false, Some(bound), Some(machine), Some(effective), Some(profile));
    let fallback = binding_image(false, None, Some(machine), Some(effective), Some(profile));
    assert(held == Some(bound) && triggered == Some(machine) && managed == Some(profile) && absent == Some(profile) && installed == Some(bound) && fallback == Some(effective)); // checks binding_image_rule with custom_runtime_authority_client::check_binding_image in custom_runtime_authority_cases::custom_image_fallback_keeps_its_authority_order
}

pub fn check_custom_capture_image(profile: &str) {
    let managed = custom_capture_image(true, Some(profile));
    let absent = custom_capture_image(false, None);
    let custom = custom_capture_image(false, Some(profile));
    assert(managed is None && absent is None && custom == Some(profile)); // checks custom_capture_image_rule with custom_runtime_authority_client::check_custom_capture_image in custom_runtime_authority_cases::custom_origin_requires_the_complete_profile_and_native_home
}

pub fn check_custom_origin_identity(saved: RuntimeProfileIdentity<'_>, observed: RuntimeProfileIdentity<'_>) {
    let ghost identity = saved.sandbox@ == observed.sandbox@ && saved.owner@ == observed.owner@
        && saved.profile@ == observed.profile@ && saved.revision == observed.revision
        && saved.digest@ == observed.digest@ && custom_image_identity(saved.image, observed.image);
    let same = custom_origin_identity(saved, observed);
    assert(same == identity); // checks custom_origin_identity_rule with custom_runtime_authority_client::check_custom_origin_identity in custom_runtime_authority_cases::custom_origin_requires_the_complete_profile_and_native_home
}

pub fn check_custom_home_identity(
    sandbox: &str, request: &str, native: bool, request_exact: bool, receipt: bool, claim: bool,
) {
    let same = custom_home_identity(sandbox, request, native, request_exact, receipt, claim);
    assert(same <==> sandbox@ == request@ && native && request_exact && receipt && claim); // checks custom_home_identity_rule with custom_runtime_authority_client::check_custom_home_identity in custom_runtime_authority_cases::custom_origin_requires_the_complete_profile_and_native_home
}

pub fn check_custom_migration_request(key: &str, revision: u64, current: u64) {
    let accepted = custom_migration_request(key, revision, current);
    assert(accepted <==> 0 < revision <= current && key.spec_bytes().len() <= 256 && has_non_whitespace(key@) && !cma_sandbox_domain::home_recovery::has_control_character(key@)); // checks custom_migration_request_rule with custom_runtime_authority_client::check_custom_migration_request in custom_runtime_authority_cases::custom_migration_obeys_key_revision_and_repository_bounds
}

pub fn check_custom_repository_size() {
    let edge = custom_repository_size(512);
    let over = custom_repository_size(513);
    assert(edge && !over); // checks custom_repository_size_rule with custom_runtime_authority_client::check_custom_repository_size in custom_runtime_authority_cases::custom_migration_obeys_key_revision_and_repository_bounds
}

pub fn check_custom_repository<'a>(repository: &'a str, leaf: &'a [u8]) {
    let actual = custom_repository(Some((repository, leaf)));
    let missing = custom_repository(None);
    assert((actual == Some(repository) <==> (forall |i: int| 0 <= i < leaf@.len() ==> #[trigger] leaf@[i] != b':')) && missing is None); // checks custom_repository_rule with custom_runtime_authority_client::check_custom_repository in custom_runtime_authority_cases::custom_migration_obeys_key_revision_and_repository_bounds
}

pub fn check_custom_repository_match(profile: Option<&str>, expected: Option<&str>, target: Option<&str>) {
    let matching = custom_repository_matches(profile, expected, target);
    assert(matching <==> custom_image_identity(profile, expected) && custom_image_identity(profile, target)); // checks custom_repository_match_rule with custom_runtime_authority_client::check_custom_repository_match in custom_runtime_authority_cases::custom_migration_obeys_key_revision_and_repository_bounds
}

pub fn check_custom_runtime_validation() {
    let old = custom_runtime_validation::<u8>(None);
    let rejected = custom_runtime_validation(Some(Err(41u8)));
    assert(old == Ok(()) && rejected == Err(41u8)); // checks custom_runtime_validation_rule with custom_runtime_authority_client::check_custom_runtime_validation in custom_runtime_authority_cases::custom_state_matches_only_its_pending_or_completed_image
}

pub fn check_custom_state(source: u64, maximum: u64, old: &str, new: &str, completed: Option<bool>) {
    let still_old = custom_state_valid(CustomRuntimeState {
        source_generation: source, high_water: maximum, expected: old, target: new,
        effective: old, completion: completed,
    });
    assert(still_old <==> 0 < source <= maximum && old@ != new@ && completed is None); // checks custom_state_rule with custom_runtime_authority_client::check_custom_state in custom_runtime_authority_cases::custom_state_matches_only_its_pending_or_completed_image
}

pub fn check_custom_update_request(old: &str, new: &str)
    requires old@ != new@,
{
    let pending = RuntimeUpdateRequest { automatic: false, image: new, completed: false, started: false };
    let exact = custom_update_request_valid(true, Some(pending), Some(new), old, new);
    let old_admitted = custom_update_request_valid(true, Some(pending), Some(old), old, new);
    let missing = custom_update_request_valid(true, None, Some(new), old, new);
    let automatic = custom_update_request_valid(true, Some(RuntimeUpdateRequest { automatic: true, ..pending }), None, old, new);
    let completed = custom_update_request_valid(false, None, Some(new), old, new);
    assert(exact && old_admitted && !missing && !automatic && !completed); // checks custom_update_request_rule with custom_runtime_authority_client::check_custom_update_request in custom_runtime_authority_cases::a_pending_runtime_update_keeps_its_original_manual_request
}

pub fn check_retained_custom_binding<'a>(handle: &'a str, old: &'a str, new: &'a str)
    requires old@ != new@,
{
    let valid = RetainedCustomBinding {
        handle, required_handle: handle, image: new, effective: old, target: new, pending: true,
        target_admitted: true, status: SandboxStatus::Active, started: true,
        source_generation: 4, generation: Some(5),
    };
    let accepted = retained_custom_binding(valid);
    let current = retained_custom_binding(RetainedCustomBinding { generation: None, image: old, ..valid });
    let stale = retained_custom_binding(RetainedCustomBinding { generation: Some(4), ..valid });
    let unstarted = retained_custom_binding(RetainedCustomBinding { started: false, ..valid });
    let failed = retained_custom_binding(RetainedCustomBinding { target_admitted: false, status: SandboxStatus::Failed, ..valid });
    let unadmitted = retained_custom_binding(RetainedCustomBinding { target_admitted: false, ..valid });
    assert(accepted && current && !stale && !unstarted && failed && !unadmitted); // checks retained_custom_binding_rule with custom_runtime_authority_client::check_retained_custom_binding in custom_runtime_authority_cases::the_retained_runtime_admits_only_its_started_successor
}

pub fn check_legacy_recovery_coordinates() {
    let eligible = LegacyRecoveryCoordinates {
        status: SandboxStatus::Failed, has_runtime: false, has_operation: false, has_work_lease: false,
        failure_class: Some("provisioning_failed"), has_failed_provision: false, has_runtime_provision: false,
        has_home_recovery: false, has_checkpoint: false, has_recovery: false, recovery_attempted: false,
        suspended_generation: Some(4), high_water: 5,
    };
    let failed = legacy_recovery_coordinates(eligible);
    let at_water_mark = legacy_recovery_coordinates(LegacyRecoveryCoordinates { suspended_generation: Some(5), ..eligible });
    let already = legacy_recovery_coordinates(LegacyRecoveryCoordinates { recovery_attempted: true, ..eligible });
    assert(failed && !at_water_mark && !already); // checks legacy_recovery_coordinates_rule with custom_runtime_authority_client::check_legacy_recovery_coordinates in custom_runtime_authority_cases::the_legacy_recovery_candidate_keeps_the_exact_suspended_generation
}

}
