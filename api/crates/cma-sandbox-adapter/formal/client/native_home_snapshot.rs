use cma_sandbox_adapter::native_home_snapshot_policy::*;
use vstd::prelude::*;

verus! {

pub fn snapshot_preserves_original_observed_evidence() {
    proof { reveal_strlit("retained"); reveal_strlit("changed"); }
    let added = snapshot_retains_evidence(None, Some("retained"));
    let same = snapshot_retains_evidence(Some("retained"), Some("retained"));
    let lost = snapshot_retains_evidence(Some("retained"), None);
    let changed = snapshot_retains_evidence(Some("retained"), Some("changed"));
    assert(added && same && !lost && !changed); // checks snapshot_retains_evidence_rule with native_home_snapshot::snapshot_preserves_original_observed_evidence in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn readiness_may_advance_but_never_regress() {
    let pending = snapshot_ready_progress(false, false);
    let advanced = snapshot_ready_progress(false, true);
    let retained = snapshot_ready_progress(true, true);
    let regressed = snapshot_ready_progress(true, false);
    assert(pending && advanced && retained && !regressed); // checks snapshot_ready_progress_rule with native_home_snapshot::readiness_may_advance_but_never_regress in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn the_source_is_only_needed_before_the_creation_cut() {
    let needed = snapshot_requires_source(None);
    let retained = snapshot_requires_source(Some("2025-01-01T00:00:00Z"));
    assert(needed && !retained); // checks snapshot_requires_source_rule with native_home_snapshot::the_source_is_only_needed_before_the_creation_cut in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn content_lookup_uses_the_actual_bound_content_name() {
    let name = snapshot_content_lookup(Some("content"), false);
    let pending = snapshot_content_lookup(None, false);
    let missing = snapshot_content_lookup(None, true);
    proof {
        let correct = match name {
            SnapshotContentLookup::Named(actual) => actual@ == "content"@,
            _ => false,
        };
        assert(correct && pending is Pending && missing is MissingReadyContent); // checks snapshot_content_lookup_rule with native_home_snapshot::content_lookup_uses_the_actual_bound_content_name in native_home_snapshot::snapshot_validation_preserves_typed_refusals
    }
}

pub fn ready_requires_a_returned_handle() {
    let waiting = snapshot_has_ready_handle(false, None);
    let ready = snapshot_has_ready_handle(true, Some("handle"));
    let missing = snapshot_has_ready_handle(true, None);
    assert(waiting && ready && !missing); // checks snapshot_has_ready_handle_rule with native_home_snapshot::ready_requires_a_returned_handle in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn snapshot_labels_have_bounded_alphanumeric_ends() {
    let max = snapshot_label_syntax(63, Some(b'A'), Some(b'9'));
    let long = snapshot_label_syntax(64, Some(b'A'), Some(b'9'));
    let dot = snapshot_label_syntax(2, Some(b'.'), Some(b'9'));
    let none = snapshot_label_syntax(1, None, Some(b'9'));
    assert(max && !long && !dot && !none); // checks snapshot_label_syntax_rule with native_home_snapshot::snapshot_labels_have_bounded_alphanumeric_ends in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn snapshot_labels_use_the_original_ascii_alphabet() {
    let dot = snapshot_label_byte(b'.');
    let underscore = snapshot_label_byte(b'_');
    let hyphen = snapshot_label_byte(b'-');
    let upper = snapshot_label_byte(b'A');
    let slash = snapshot_label_byte(b'/');
    assert(dot && underscore && hyphen && upper && !slash); // checks snapshot_label_byte_rule with native_home_snapshot::snapshot_labels_use_the_original_ascii_alphabet in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn snapshot_domains_require_all_labels_within_the_byte_limit() {
    let max = snapshot_subdomain(253, true);
    let long = snapshot_subdomain(254, true);
    let empty_label = snapshot_subdomain(5, false);
    let empty = snapshot_subdomain(0, true);
    assert(max && !long && !empty_label && !empty); // checks snapshot_subdomain_rule with native_home_snapshot::snapshot_domains_require_all_labels_within_the_byte_limit in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn snapshot_identity_rejects_control_and_trim_changes() {
    proof { reveal_strlit("id"); reveal_strlit(" id"); reveal_strlit(""); }
    let exact = snapshot_identity_text("id", "id", false);
    let control = snapshot_identity_text("id", "id", true);
    let trimmed = snapshot_identity_text(" id", "id", false);
    let empty = snapshot_identity_text("", "", false);
    assert(exact && !control && !trimmed && !empty); // checks snapshot_identity_text_rule with native_home_snapshot::snapshot_identity_rejects_control_and_trim_changes in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn only_existing_object_conflict_enters_snapshot_readback() {
    proof { reveal_strlit("AlreadyExists"); reveal_strlit("Conflict"); }
    let exists = snapshot_already_exists(409, "AlreadyExists");
    let conflict = snapshot_already_exists(409, "Conflict");
    let wrong_status = snapshot_already_exists(400, "AlreadyExists");
    assert(exists && !conflict && !wrong_status); // checks snapshot_already_exists_rule with native_home_snapshot::only_existing_object_conflict_enters_snapshot_readback in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn snapshot_fields_match_each_actual_value() {
    proof { reveal_strlit("one"); reveal_strlit("two"); reveal_strlit("three"); reveal_strlit("foreign"); }
    let expected = ("one", "two", "three");
    let exact = snapshot_exact_fields((Some("one"), Some("two"), Some("three")), expected);
    let wrong_first = snapshot_exact_fields((Some("foreign"), Some("two"), Some("three")), expected);
    let wrong_second = snapshot_exact_fields((Some("one"), Some("foreign"), Some("three")), expected);
    let wrong_third = snapshot_exact_fields((Some("one"), Some("two"), Some("foreign")), expected);
    let omitted = snapshot_exact_fields((Some("one"), Some("two"), None), expected);
    assert(exact && !wrong_first && !wrong_second && !wrong_third && !omitted); // checks snapshot_exact_fields_rule with native_home_snapshot::snapshot_fields_match_each_actual_value in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn snapshot_object_requires_original_identity_without_an_owner() {
    proof { reveal_strlit("namespace"); reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit(""); reveal_strlit("wrong"); }
    let expected = ("namespace", "name");
    let seen = (Some("namespace"), Some("name"), Some("uid"));
    let exact = snapshot_object_identity(seen, expected, false, false);
    let deleting = snapshot_object_identity(seen, expected, true, false);
    let owned = snapshot_object_identity(seen, expected, false, true);
    let missing_uid = snapshot_object_identity((Some("namespace"), Some("name"), Some("")), expected, false, false);
    let unrelated = snapshot_object_identity((Some("namespace"), Some("wrong"), Some("uid")), expected, false, false);
    assert(exact && !deleting && !owned && !missing_uid && !unrelated); // checks snapshot_object_identity_rule with native_home_snapshot::snapshot_object_requires_original_identity_without_an_owner in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn snapshot_requires_request_annotation_and_equal_spec() {
    proof { reveal_strlit("request"); reveal_strlit("foreign"); }
    let match_all = snapshot_request_matches(Some("request"), "request", true);
    let different_spec = snapshot_request_matches(Some("request"), "request", false);
    let different_request = snapshot_request_matches(Some("foreign"), "request", true);
    let missing = snapshot_request_matches(None, "request", true);
    assert(match_all && !different_spec && !different_request && !missing); // checks snapshot_request_matches_rule with native_home_snapshot::snapshot_requires_request_annotation_and_equal_spec in native_home_snapshot::snapshot_validation_preserves_typed_refusals
}

pub fn snapshot_epoch_has_a_positive_wire_value() {
    let missing = snapshot_epoch_is_present(0);
    let first = snapshot_epoch_is_present(1);
    assert(!missing && first); // checks snapshot_epoch_is_present_rule with native_home_snapshot::snapshot_epoch_has_a_positive_wire_value in native_home_snapshot::native_snapshot_observation_requires_exact_ready_evidence
}

pub fn snapshot_namespace_requires_the_actual_same_value() {
    proof { reveal_strlit("namespace"); reveal_strlit("foreign"); }
    let exact = snapshot_namespace_matches("namespace", "namespace");
    let wrong = snapshot_namespace_matches("foreign", "namespace");
    assert(exact && !wrong); // checks snapshot_namespace_matches_rule with native_home_snapshot::snapshot_namespace_requires_the_actual_same_value in native_home_snapshot::native_snapshot_create_preserves_provider_and_source_order
}

pub fn snapshot_source_rejects_replacement_and_deletion() {
    proof { reveal_strlit("namespace"); reveal_strlit("uid"); reveal_strlit("foreign"); }
    let exact = snapshot_source_matches(Some("namespace"), Some("uid"), false, "namespace", "uid");
    let deleting = snapshot_source_matches(Some("namespace"), Some("uid"), true, "namespace", "uid");
    let rebound = snapshot_source_matches(Some("namespace"), Some("foreign"), false, "namespace", "uid");
    let foreign_namespace = snapshot_source_matches(Some("foreign"), Some("uid"), false, "namespace", "uid");
    let missing = snapshot_source_matches(Some("namespace"), None, false, "namespace", "uid");
    assert(exact && !deleting && !rebound && !foreign_namespace && !missing); // checks snapshot_source_matches_rule with native_home_snapshot::snapshot_source_rejects_replacement_and_deletion in native_home_snapshot::native_snapshot_create_preserves_provider_and_source_order
}

pub fn ready_snapshot_requires_all_four_observations() {
    let value = Some("evidence");
    let pending = snapshot_ready_evidence(false, None, None, None, None);
    let complete = snapshot_ready_evidence(true, value, value, value, value);
    let missing_cut = snapshot_ready_evidence(true, None, value, value, value);
    let missing_name = snapshot_ready_evidence(true, value, None, value, value);
    let missing_uid = snapshot_ready_evidence(true, value, value, None, value);
    let missing_handle = snapshot_ready_evidence(true, value, value, value, None);
    assert(pending && complete && !missing_cut && !missing_name && !missing_uid && !missing_handle); // checks snapshot_ready_evidence_rule with native_home_snapshot::ready_snapshot_requires_all_four_observations in native_home_snapshot::native_snapshot_observation_requires_exact_ready_evidence
}


pub fn transition_pins_both_snapshot_identity_fields() {
    proof { reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit("other"); }
    let same = snapshot_transition_identity("name", "name", "uid", "uid");
    let name_changed = snapshot_transition_identity("name", "other", "uid", "uid");
    let uid_changed = snapshot_transition_identity("name", "name", "uid", "other");
    assert(same && !name_changed && !uid_changed); // checks snapshot_transition_identity_rule with native_home_snapshot::transition_pins_both_snapshot_identity_fields in native_home_snapshot::snapshot_transition_requires_exact_name_and_uid
}

pub fn content_deletion_precedes_missing_identity() {
    proof { reveal_strlit(""); reveal_strlit("uid"); }
    let deleting = snapshot_content_uid(true, None);
    let missing = snapshot_content_uid(false, None);
    let empty = snapshot_content_uid(false, Some(""));
    let present = snapshot_content_uid(false, Some("uid"));
    assert(deleting == Err("native snapshot content is deleting") && missing == Err("native snapshot content lacks identity") && empty == missing && present == Ok("uid")); // checks snapshot_content_uid_rule with native_home_snapshot::content_deletion_precedes_missing_identity in native_home_snapshot::snapshot_content_refusal_starts_with_deletion_and_uid
}

pub fn pending_snapshot_has_its_requested_name() {
    proof { reveal_strlit("name"); reveal_strlit("foreign"); }
    let same = snapshot_observation_name("name", "name");
    let foreign = snapshot_observation_name("foreign", "name");
    assert(same && !foreign); // checks snapshot_observation_name_rule with native_home_snapshot::pending_snapshot_has_its_requested_name in native_home_snapshot::pending_snapshot_requires_paired_evidence
}

pub fn content_has_both_valid_identities_or_neither() {
    let absent = snapshot_content_pair(None, None, false, false);
    let both = snapshot_content_pair(Some("name"), Some("uid"), true, true);
    let name_only = snapshot_content_pair(Some("name"), None, true, false);
    let uid_only = snapshot_content_pair(None, Some("uid"), false, true);
    let bad_uid = snapshot_content_pair(Some("name"), Some("uid"), true, false);
    assert(absent && both && !name_only && !uid_only && !bad_uid); // checks snapshot_content_pair_rule with native_home_snapshot::content_has_both_valid_identities_or_neither in native_home_snapshot::pending_snapshot_requires_paired_evidence
}

pub fn handle_requires_a_content_identity() {
    let none = snapshot_handle_has_content(None, None, false);
    let orphan = snapshot_handle_has_content(Some("handle"), None, true);
    let complete = snapshot_handle_has_content(Some("handle"), Some("name"), true);
    let invalid = snapshot_handle_has_content(Some("handle"), Some("name"), false);
    assert(none && !orphan && complete && !invalid); // checks snapshot_handle_has_content_rule with native_home_snapshot::handle_requires_a_content_identity in native_home_snapshot::pending_snapshot_requires_paired_evidence
}

}
