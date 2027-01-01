use cma_sandbox_adapter::lifecycle_policy::*;
use vstd::prelude::*;

verus! {

pub fn client_authority_requires_the_original_instances_and_values() {
    let exact = sandbox_client_authority(true, true, true, true, true);
    let pools = sandbox_client_authority(false, true, true, true, true);
    let capacity = sandbox_client_authority(true, false, true, true, true);
    let config = sandbox_client_authority(true, true, false, true, true);
    let scope = sandbox_client_authority(true, true, true, false, true);
    let startup = sandbox_client_authority(true, true, true, true, false);
    assert(exact && !pools && !capacity && !config && !scope && !startup); // checks sandbox_client_authority_rule with native_lifecycle::client_authority_requires_the_original_instances_and_values in native_lifecycle::native_client_requires_the_original_provider_evidence
}

pub fn owned_sandbox_needs_both_exact_labels_and_nonempty_evidence() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit(""); }
    let exact = sandbox_owned_metadata(Some("a"), "a", Some("a"), "a", Some("a"), Some("b"));
    let namespace = sandbox_owned_metadata(Some("b"), "a", Some("a"), "a", Some("a"), Some("b"));
    let owner = sandbox_owned_metadata(Some("a"), "a", Some("b"), "a", Some("a"), Some("b"));
    let uid = sandbox_owned_metadata(Some("a"), "a", Some("a"), "a", Some(""), Some("b"));
    let version = sandbox_owned_metadata(Some("a"), "a", Some("a"), "a", Some("a"), Some(""));
    let missing = sandbox_owned_metadata(Some("a"), "a", Some("a"), "a", Some("a"), None);
    assert(exact && !namespace && !owner && !uid && !version && !missing); // checks sandbox_owned_metadata_rule with native_lifecycle::owned_sandbox_needs_both_exact_labels_and_nonempty_evidence in native_lifecycle::native_client_requires_the_original_provider_evidence
}

pub fn suspended_prefetch_requires_a_current_owned_suspended_member() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("Suspended"); reveal_strlit("Running"); }
    let exact = sandbox_suspended_prefetch(Some("a"), "a", Some("Suspended"), true);
    let changed = sandbox_suspended_prefetch(Some("b"), "a", Some("Suspended"), true);
    let running = sandbox_suspended_prefetch(Some("a"), "a", Some("Running"), true);
    let foreign = sandbox_suspended_prefetch(Some("a"), "a", Some("Suspended"), false);
    assert(exact && !changed && !running && !foreign); // checks sandbox_suspended_prefetch_rule with native_lifecycle::suspended_prefetch_requires_a_current_owned_suspended_member in native_lifecycle::native_client_requires_the_original_provider_evidence
}

pub fn inventory_keeps_the_inclusive_original_count_bound() {
    let at = sandbox_inventory_count_allowed(10_000);
    let over = sandbox_inventory_count_allowed(10_001);
    assert(at && !over); // checks sandbox_inventory_count_rule with native_lifecycle::inventory_keeps_the_inclusive_original_count_bound in native_lifecycle::native_client_requires_the_original_provider_evidence
}

pub fn binding_needs_readiness_or_a_live_resumed_member() {
    let resumed = sandbox_ready_for_binding(false, true, None);
    let ready = sandbox_ready_for_binding(false, false, Some(true));
    let pending = sandbox_ready_for_binding(false, false, Some(false));
    let unknown = sandbox_ready_for_binding(false, false, None);
    let deleting = sandbox_ready_for_binding(true, true, None);
    assert(resumed && ready && !pending && !unknown && !deleting); // checks sandbox_ready_for_binding_rule with native_lifecycle::binding_needs_readiness_or_a_live_resumed_member in native_lifecycle::native_client_requires_the_original_provider_evidence
}

pub fn allocation_key_requires_the_original_nonempty_sandbox() {
    proof { reveal_strlit("one"); reveal_strlit("two"); reveal_strlit(""); }
    let exact = allocation_sandbox_key_matches(Some("one"), "one");
    let foreign = allocation_sandbox_key_matches(Some("two"), "one");
    let empty = allocation_sandbox_key_matches(Some(""), "");
    let missing = allocation_sandbox_key_matches(None, "one");
    assert(exact && !foreign && !empty && !missing); // checks allocation_sandbox_key_rule with native_lifecycle::allocation_key_requires_the_original_nonempty_sandbox in native_lifecycle::native_request_policy_keeps_original_authority_and_limits
}

pub fn original_resource_quantity_has_inclusive_bounds() {
    let min = sandbox_resource_size_allowed(Some(1));
    let max = sandbox_resource_size_allowed(Some(1_048_576));
    let zero = sandbox_resource_size_allowed(Some(0));
    let above = sandbox_resource_size_allowed(Some(1_048_577));
    let invalid = sandbox_resource_size_allowed(None);
    assert(min && max && !zero && !above && !invalid); // checks sandbox_resource_size_rule with native_lifecycle::original_resource_quantity_has_inclusive_bounds in native_lifecycle::native_request_policy_keeps_original_authority_and_limits
}

pub fn prepared_provider_request_checks_all_original_conditions() {
    proof { reveal_strlit("owner"); reveal_strlit("foreign"); }
    let original = sandbox_provider_request_allowed(Some("owner"), "owner", 1, false, false);
    let unrelated = sandbox_provider_request_allowed(Some("foreign"), "owner", 1, false, false);
    let missing = sandbox_provider_request_allowed(None, "owner", 1, false, false);
    let empty = sandbox_provider_request_allowed(Some("owner"), "owner", 0, false, false);
    let timeout = sandbox_provider_request_allowed(Some("owner"), "owner", 1, true, false);
    let token = sandbox_provider_request_allowed(Some("owner"), "owner", 1, false, true);
    assert(original && !unrelated && !missing && !empty && !timeout && !token); // checks sandbox_provider_request_rule with native_lifecycle::prepared_provider_request_checks_all_original_conditions in native_lifecycle::native_request_policy_keeps_original_authority_and_limits
}

pub fn deployment_requires_every_field_and_the_inclusive_control_key_range() {
    let min = sandbox_deployment_allowed(true, true, true, None, true, 32);
    let max = sandbox_deployment_allowed(true, true, true, Some(true), true, 8192);
    let namespace = sandbox_deployment_allowed(false, true, true, None, true, 32);
    let deployment = sandbox_deployment_allowed(true, false, true, None, true, 32);
    let account = sandbox_deployment_allowed(true, true, false, None, true, 32);
    let class = sandbox_deployment_allowed(true, true, true, Some(false), true, 32);
    let secret = sandbox_deployment_allowed(true, true, true, None, false, 32);
    let short = sandbox_deployment_allowed(true, true, true, None, true, 31);
    let long = sandbox_deployment_allowed(true, true, true, None, true, 8193);
    assert(min && max && !namespace && !deployment && !account && !class && !secret && !short && !long); // checks sandbox_deployment_rule with native_lifecycle::deployment_requires_every_field_and_the_inclusive_control_key_range in native_lifecycle::native_deployment_and_handle_require_all_identity_fields
}

pub fn handle_requires_both_name_and_uid() {
    let both = sandbox_handle_identity_allowed(true, true);
    let name = sandbox_handle_identity_allowed(true, false);
    let uid = sandbox_handle_identity_allowed(false, true);
    let neither = sandbox_handle_identity_allowed(false, false);
    assert(both && !name && !uid && !neither); // checks sandbox_handle_identity_rule with native_lifecycle::handle_requires_both_name_and_uid in native_lifecycle::native_deployment_and_handle_require_all_identity_fields
}

pub fn finalization_requires_every_original_incarnation_field() {
    proof { reveal_strlit("scope"); reveal_strlit("namespace"); reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit("digest"); reveal_strlit("other"); }
    let retained = LifecycleIncarnation { scope: "scope", namespace: "namespace", name: "name", uid: "uid", generation: 4, identity_digest: "digest" };
    let exact = lifecycle_incarnation_matches(retained, retained);
    let scope = lifecycle_incarnation_matches(LifecycleIncarnation { scope: "other", ..retained }, retained);
    let namespace = lifecycle_incarnation_matches(LifecycleIncarnation { namespace: "other", ..retained }, retained);
    let name = lifecycle_incarnation_matches(LifecycleIncarnation { name: "other", ..retained }, retained);
    let uid = lifecycle_incarnation_matches(LifecycleIncarnation { uid: "other", ..retained }, retained);
    let generation = lifecycle_incarnation_matches(LifecycleIncarnation { generation: 5, ..retained }, retained);
    let digest = lifecycle_incarnation_matches(LifecycleIncarnation { identity_digest: "other", ..retained }, retained);
    assert(exact && !scope && !namespace && !name && !uid && !generation && !digest); // checks lifecycle_incarnation_rule with native_lifecycle::finalization_requires_every_original_incarnation_field in native_lifecycle::native_lifecycle_keeps_original_authority
}

pub fn only_the_spec_stamp_is_exempt_from_annotation_equality() {
    proof { reveal_strlit("spec"); reveal_strlit("key"); reveal_strlit("value"); reveal_strlit("changed"); }
    let spec = lifecycle_annotation_matches("spec", "spec", None, "value");
    let exact = lifecycle_annotation_matches("key", "spec", Some("value"), "value");
    let missing = lifecycle_annotation_matches("key", "spec", None, "value");
    let changed = lifecycle_annotation_matches("key", "spec", Some("changed"), "value");
    assert(spec && exact && !missing && !changed); // checks lifecycle_annotation_rule with native_lifecycle::only_the_spec_stamp_is_exempt_from_annotation_equality in native_lifecycle::native_lifecycle_keeps_original_authority
}

pub fn an_existing_name_is_reused_only_for_ordinary_create() {
    let ordinary = lifecycle_named_create(Some(7u8), false);
    let receipt = lifecycle_named_create(Some(7u8), true);
    let missing_ordinary = lifecycle_named_create::<u8>(None, false);
    let missing_receipt = lifecycle_named_create::<u8>(None, true);
    let ghost reused = match ordinary { LifecycleCreatePlan::Reuse(value) => value == 7, _ => false };
    assert(reused && receipt is ExistingRefusal && missing_ordinary is Post && missing_receipt is Post); // checks lifecycle_named_create_rule with native_lifecycle::an_existing_name_is_reused_only_for_ordinary_create in native_lifecycle::named_create_keeps_receipt_and_readback_distinct
}

pub fn a_failed_post_can_be_recovered_only_for_ordinary_create() {
    let ordinary = lifecycle_create_response::<u8, u8>(Err(4), false);
    let receipt = lifecycle_create_response::<u8, u8>(Err(4), true);
    let success = lifecycle_create_response::<u8, u8>(Ok(7), true);
    let ghost readback = match ordinary { LifecyclePostResult::ReadOriginal(error) => error == 4, _ => false };
    let ghost refused = match receipt { LifecyclePostResult::Failed(error) => error == 4, _ => false };
    let ghost applied = match success { LifecyclePostResult::Applied(value) => value == 7, _ => false };
    assert(readback && refused && applied); // checks lifecycle_create_response_rule with native_lifecycle::a_failed_post_can_be_recovered_only_for_ordinary_create in native_lifecycle::named_create_keeps_receipt_and_readback_distinct
}

pub fn journaled_create_requires_the_original_key() {
    proof { reveal_strlit("key"); }
    let journaled = lifecycle_create_authority(true, Some("key"));
    let missing = lifecycle_create_authority(true, None);
    let ordinary = lifecycle_create_authority(false, Some("key"));
    let legacy = lifecycle_create_authority(false, None);
    let journaled_ok = match journaled {
        CreateAuthority::Journaled(key) => key == "key",
        _ => false,
    };
    let ordinary_ok = match ordinary {
        CreateAuthority::Ordinary(Some(key)) => key == "key",
        _ => false,
    };
    assert(journaled_ok && ordinary_ok && matches!(missing, CreateAuthority::Missing) && matches!(legacy, CreateAuthority::Ordinary(None))); // checks lifecycle_create_rule with native_lifecycle::journaled_create_requires_the_original_key in native_lifecycle::native_lifecycle_keeps_original_authority
}

pub fn discovery_requires_the_exact_resource_name() {
    proof { reveal_strlit("sandboxes"); reveal_strlit("sandbox"); }
    let exact = lifecycle_api_resource("sandboxes", "sandboxes");
    let foreign = lifecycle_api_resource("sandbox", "sandboxes");
    assert(exact && !foreign); // checks lifecycle_resource_rule with native_lifecycle::discovery_requires_the_exact_resource_name in native_lifecycle::native_lifecycle_keeps_original_authority
}

pub fn member_presence_uses_the_original_uid() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let original = lifecycle_member_exists(Some("a"), "a");
    let replacement = lifecycle_member_exists(Some("b"), "a");
    let absent = lifecycle_member_exists(None, "a");
    assert(original && !replacement && !absent); // checks lifecycle_member_rule with native_lifecycle::member_presence_uses_the_original_uid in native_lifecycle::native_lifecycle_keeps_original_authority
}

pub fn mode_patch_preserves_the_two_exact_tokens() {
    proof { reveal_strlit("Suspended"); reveal_strlit("Running"); }
    let suspended = lifecycle_mode(true);
    let running = lifecycle_mode(false);
    assert(suspended@ == "Suspended"@ && running@ == "Running"@); // checks lifecycle_mode_rule with native_lifecycle::mode_patch_preserves_the_two_exact_tokens in native_lifecycle::native_lifecycle_keeps_original_authority
}

pub fn only_a_definitive_not_found_settles_a_delete_error() {
    let missing = lifecycle_missing_delete(404);
    let conflict = lifecycle_missing_delete(409);
    let gone = lifecycle_missing_delete(410);
    assert(missing && !conflict && !gone); // checks lifecycle_missing_delete_rule with native_lifecycle::only_a_definitive_not_found_settles_a_delete_error in native_lifecycle::native_lifecycle_keeps_original_authority
}

pub fn admitted_metadata_needs_exact_live_name_and_upgrade() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let matched = admitted_metadata_matches("a", "a", false, Some("b"), Some("b"));
    let no_upgrade = admitted_metadata_matches("a", "a", false, None, None);
    let deleting = admitted_metadata_matches("a", "a", true, Some("b"), Some("b"));
    let replacement = admitted_metadata_matches("b", "a", false, Some("b"), Some("b"));
    let mismatch = admitted_metadata_matches("a", "a", false, Some("a"), Some("b"));
    let unknown = admitted_metadata_matches("a", "a", false, None, Some("b"));
    assert(matched && no_upgrade && !deleting && !replacement && !mismatch && !unknown); // checks lifecycle_metadata_rule with native_lifecycle::admitted_metadata_needs_exact_live_name_and_upgrade in native_lifecycle::native_lifecycle_keeps_original_authority
}

pub fn volume_scope_requires_original_subject_even_with_matching_provider() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let exact = legacy_volume_scope_matches(Some("a"), "a", Some("a"), "a", false, Some("a"), "a");
    let deleting = legacy_volume_scope_matches(Some("a"), "a", Some("a"), "a", true, Some("a"), "a");
    let subject = legacy_volume_scope_matches(Some("a"), "a", Some("a"), "a", false, Some("b"), "a");
    let namespace = legacy_volume_scope_matches(None, "a", Some("a"), "a", false, Some("a"), "a");
    let deployment = legacy_volume_scope_matches(Some("a"), "a", Some("b"), "a", false, Some("a"), "a");
    assert(exact && !deleting && !subject && !namespace && !deployment); // checks lifecycle_volume_scope_rule with native_lifecycle::volume_scope_requires_original_subject_even_with_matching_provider in native_lifecycle::native_lifecycle_keeps_original_authority
}

pub fn lifecycle_catalog_checks_every_requested_resource() {
    proof { reveal_strlit("sandboxclaims"); reveal_strlit("sandboxwarmpools"); reveal_strlit("other"); }
    let required: &[&str] = &["sandboxclaims", "sandboxwarmpools"];
    let complete: &[&str] = &["other", "sandboxwarmpools", "sandboxclaims"];
    let missing_claim: &[&str] = &["other", "sandboxwarmpools"];
    let missing_pool: &[&str] = &["sandboxclaims", "other"];
    let exact = lifecycle_required_resources_present(complete, required);
    let no_claim = lifecycle_required_resources_present(missing_claim, required);
    let no_pool = lifecycle_required_resources_present(missing_pool, required);
    assert(exact && !no_claim && !no_pool); // checks lifecycle_required_resources_rule with native_lifecycle::lifecycle_catalog_checks_every_requested_resource in native_lifecycle::lifecycle_discovery_requires_every_original_resource
}

pub fn every_submitted_annotation_except_the_spec_stamp_matches() {
    proof {
        reveal_strlit("spec"); reveal_strlit("name"); reveal_strlit("other");
        reveal_strlit("actual"); reveal_strlit("expected");
    }
    let exact: &[(&str, Option<&str>, &str)] = &[("spec", None, "expected"), ("name", Some("expected"), "expected")];
    let changed: &[(&str, Option<&str>, &str)] = &[("spec", None, "expected"), ("other", Some("actual"), "expected")];
    let missing: &[(&str, Option<&str>, &str)] = &[("name", None, "expected"), ("spec", None, "expected")];
    let exact = lifecycle_annotations_match(exact, "spec");
    let changed = lifecycle_annotations_match(changed, "spec");
    let missing = lifecycle_annotations_match(missing, "spec");
    assert(exact && !changed && !missing); // checks lifecycle_annotations_rule with native_lifecycle::every_submitted_annotation_except_the_spec_stamp_matches in native_lifecycle::lifecycle_checks_every_submitted_annotation
}

}
