use cma_sandbox_domain::custom_runtime_validation::*;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::resource_access::has_non_whitespace;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_custom_origin_identity(saved: RuntimeProfileIdentity<'_>, observed: RuntimeProfileIdentity<'_>) {
    let ghost identity = saved.sandbox@ == observed.sandbox@ && saved.owner@ == observed.owner@
        && saved.profile@ == observed.profile@ && saved.revision == observed.revision
        && saved.digest@ == observed.digest@ && custom_image_identity(saved.image, observed.image);
    let same = custom_origin_identity(saved, observed);
    assert(same == identity); // checks custom_origin_identity_rule with custom_runtime_validation_client::check_custom_origin_identity in custom_runtime_validation_cases::custom_origin_requires_the_complete_profile_and_native_home
}

pub fn check_custom_home_identity(
    sandbox: &str, request: &str, native: bool,
) {
    let same = custom_home_identity(sandbox, request, native);
    assert(same <==> sandbox@ == request@ && native); // checks custom_home_identity_rule with custom_runtime_validation_client::check_custom_home_identity in custom_runtime_validation_cases::custom_origin_requires_the_complete_profile_and_native_home
}

pub fn check_custom_migration_request(key: &str, revision: u64, current: u64) {
    let accepted = custom_migration_request(key, revision, current);
    assert(accepted <==> 0 < revision <= current && key.spec_bytes().len() <= 256 && has_non_whitespace(key@) && !cma_sandbox_domain::home_recovery::has_control_character(key@)); // checks custom_migration_request_rule with custom_runtime_validation_client::check_custom_migration_request in custom_runtime_validation_cases::custom_migration_obeys_key_revision_and_repository_bounds
}

pub fn check_custom_repository_size() {
    let edge = custom_repository_size(512);
    let over = custom_repository_size(513);
    assert(edge && !over); // checks custom_repository_size_rule with custom_runtime_validation_client::check_custom_repository_size in custom_runtime_validation_cases::custom_migration_obeys_key_revision_and_repository_bounds
}

pub fn check_custom_repository<'a>(repository: &'a str, leaf: &'a [u8]) {
    let actual = custom_repository(Some((repository, leaf)));
    let missing = custom_repository(None);
    assert((actual == Some(repository) <==> (forall |i: int| 0 <= i < leaf@.len() ==> #[trigger] leaf@[i] != b':')) && missing is None); // checks custom_repository_rule with custom_runtime_validation_client::check_custom_repository in custom_runtime_validation_cases::custom_migration_obeys_key_revision_and_repository_bounds
}

pub fn check_custom_repository_match(profile: Option<&str>, expected: Option<&str>) {
    let matching = custom_repository_matches(profile, expected);
    assert(matching <==> custom_image_identity(profile, expected)); // checks custom_repository_match_rule with custom_runtime_validation_client::check_custom_repository_match in custom_runtime_validation_cases::custom_migration_obeys_key_revision_and_repository_bounds
}

pub fn check_custom_runtime_validation() {
    let old = custom_runtime_validation::<u8>(None);
    let rejected = custom_runtime_validation(Some(Err(41u8)));
    assert(old is Ok && rejected matches Err(code) && code == 41); // checks custom_runtime_validation_rule with custom_runtime_validation_client::check_custom_runtime_validation in custom_runtime_validation_cases::custom_state_matches_only_its_pending_or_completed_image
}

pub fn check_custom_state(source: u64, maximum: u64, old: &str, new: &str, completed: Option<bool>) {
    let valid = custom_state_source(source, maximum, old, new);
    assert(valid == (0 < source <= maximum && old@ != new@)); // checks custom_state_source_rule with custom_runtime_validation_client::check_custom_state in custom_runtime_validation_cases::custom_state_matches_only_its_pending_or_completed_image
    let still_old = custom_state_valid(CustomRuntimeState {
        expected: old, target: new, effective: old, completion: completed,
    });
    let installed = custom_state_valid(CustomRuntimeState {
        expected: old, target: new, effective: new, completion: completed,
    });
    assert((still_old == (completed is None || (completed matches Some(parsed) && parsed && new@ == old@))) && (installed == ((completed is None && new@ == old@) || (completed matches Some(parsed) && parsed)))); // checks custom_state_rule with custom_runtime_validation_client::check_custom_state in custom_runtime_validation_cases::custom_state_matches_only_its_pending_or_completed_image
}

pub fn check_custom_update_request(old: &str, new: &str)
    requires old@ != new@,
{
    let pending = RuntimeUpdateRequest { automatic: false, image: new, completed: false };
    let exact = custom_pending_update_valid(true, Some(pending), new);
    let missing = custom_pending_update_valid(true, None, new);
    let automatic = custom_pending_update_valid(true, Some(RuntimeUpdateRequest { automatic: true, ..pending }), new);
    let completed = custom_pending_update_valid(true, Some(RuntimeUpdateRequest { completed: true, ..pending }), new);
    let settled = custom_pending_update_valid(false, None, new);
    assert(exact && !missing && !automatic && !completed && settled); // checks custom_pending_update_rule with custom_runtime_validation_client::check_custom_update_request in custom_runtime_validation_cases::a_pending_runtime_update_keeps_its_original_manual_request
    let target = custom_admitted_update_valid(true, Some(new), old, new);
    let effective = custom_admitted_update_valid(true, Some(old), old, new);
    let wrong = custom_admitted_update_valid(false, Some(new), old, new);
    let absent = custom_admitted_update_valid(false, None, old, new);
    assert(target && effective && !wrong && absent); // checks custom_admitted_update_rule with custom_runtime_validation_client::check_custom_update_request in custom_runtime_validation_cases::a_pending_runtime_update_keeps_its_original_manual_request
}

pub fn check_retained_custom_binding(handle: &str, other: &str, old: &str, new: &str)
    requires old@ != new@, handle@ != other@,
{
    let successor = custom_binding_action(handle, handle, new, old, new, true);
    let current = custom_binding_action(handle, handle, old, old, new, false);
    let foreign = custom_binding_action(other, handle, old, old, new, true);
    let settled = custom_binding_action(handle, handle, new, old, new, false);
    assert(successor is CheckSuccessor && current is Keep && foreign is Refuse && settled is Refuse); // checks custom_binding_action_rule with custom_runtime_validation_client::check_retained_custom_binding in custom_runtime_validation_cases::the_retained_runtime_admits_only_its_started_successor
    let accepted = retained_custom_binding(SandboxStatus::Active, true, true, 4, Some(5));
    let stale = retained_custom_binding(SandboxStatus::Active, true, true, 4, Some(4));
    let unstarted = retained_custom_binding(SandboxStatus::Active, true, false, 4, Some(5));
    let failed = retained_custom_binding(SandboxStatus::Failed, false, true, 4, Some(5));
    let unadmitted = retained_custom_binding(SandboxStatus::Active, false, true, 4, Some(5));
    assert(accepted && !stale && !unstarted && failed && !unadmitted); // checks retained_custom_binding_rule with custom_runtime_validation_client::check_retained_custom_binding in custom_runtime_validation_cases::the_retained_runtime_admits_only_its_started_successor
}

}
