use cma_sandbox_adapter::hosted_provider_identity_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_provider_labels() {
    let absent = provider_labels_match(None, None);
    let omitted = provider_labels_match(None, Some("owner"));
    let exact = provider_labels_match(Some("owner"), Some("owner"));
    let foreign = provider_labels_match(Some("other"), Some("owner"));
    proof! {
        reveal_strlit("other");
        reveal_strlit("owner");
    }
    assert(absent && !omitted && exact && !foreign); // checks provider_label_matches_rule with provider_identity::check_provider_labels in provider_identity::provider_candidate_decodes_only_scoped_rows_and_refuses_duplicates
}

pub fn check_provider_scope() {
    let exact = provider_scope_matches(Some("sandbox"), "sandbox", Some("owner"), Some("owner"));
    let unknown_sandbox = provider_scope_matches(None, "sandbox", Some("owner"), Some("owner"));
    let wrong_creator = provider_scope_matches(Some("sandbox"), "sandbox", None, Some("owner"));
    assert(exact && !unknown_sandbox && !wrong_creator); // checks provider_scope_matches_rule with provider_identity::check_provider_scope in provider_identity::provider_candidate_decodes_only_scoped_rows_and_refuses_duplicates
}

pub fn check_provider_identity(observed: &ProviderIdentityRef<'_>, expected: &ProviderIdentityRef<'_>) {
    let exact = provider_identities_match(observed, expected);
    assert(exact == (observed.sandbox_id@ == expected.sandbox_id@ // checks provider_exact_identity_rule with provider_identity::check_provider_identity in provider_identity::provider_adoption_refuses_identity_before_lifecycle
        && observed.runtime_contract@ == expected.runtime_contract@
        && observed.spec_fingerprint@ == expected.spec_fingerprint@
        && observed.image_sha256@ == expected.image_sha256@
        && observed.generation == expected.generation));
}

pub fn check_provider_generation() {
    let exact = provider_generations_match(2, 2);
    let older = provider_generations_match(1, 2);
    let newer = provider_generations_match(3, 2);
    assert(exact && !older && !newer); // checks provider_generation_matches_rule with provider_identity::check_provider_generation in provider_identity::provider_candidate_decodes_only_scoped_rows_and_refuses_duplicates
}

pub fn check_provider_candidate_count() {
    let absent = provider_candidate_count_allowed(0);
    let unique = provider_candidate_count_allowed(1);
    let duplicate = provider_candidate_count_allowed(2);
    assert(absent && unique && !duplicate); // checks provider_candidate_count_rule with provider_identity::check_provider_candidate_count in provider_identity::provider_candidate_decodes_only_scoped_rows_and_refuses_duplicates
}

pub fn check_provider_inventory_distinct() {
    let unique = provider_inventory_row_unique(true, Some(true));
    let duplicate_generation = provider_inventory_row_unique(true, Some(false));
    let duplicate_handle = provider_inventory_row_unique(false, None);
    let absent_generation = provider_inventory_row_unique(true, None);
    assert(unique && !duplicate_generation && !duplicate_handle && !absent_generation); // checks provider_inventory_distinct_rule with provider_identity::check_provider_inventory_distinct in provider_identity::provider_inventory_checks_distinctness_and_lifecycle_order
}

pub fn check_provider_lifecycle_bytes() {
    let exact = provider_lifecycle_bytes_allowed(128);
    let above = provider_lifecycle_bytes_allowed(129);
    assert(exact && !above); // checks provider_lifecycle_bytes_rule with provider_identity::check_provider_lifecycle_bytes in provider_identity::provider_inventory_checks_distinctness_and_lifecycle_order
}

pub fn check_provider_lifecycle_state_scalar() {
    let tab = provider_lifecycle_state_scalar_allowed('\t');
    let del = provider_lifecycle_state_scalar_allowed('\u{7f}');
    let next_scalar = provider_lifecycle_state_scalar_allowed('\u{a0}');
    assert(!tab && !del && next_scalar); // checks provider_lifecycle_state_scalar_rule with provider_identity::check_provider_lifecycle_state_scalar in provider_identity::provider_inventory_checks_distinctness_and_lifecycle_order
}

pub fn check_provider_lifecycle_reason_length() {
    let exact = provider_lifecycle_reason_length_allowed(1_024);
    let above = provider_lifecycle_reason_length_allowed(1_025);
    assert(exact && !above); // checks provider_lifecycle_reason_length_rule with provider_identity::check_provider_lifecycle_reason_length in provider_identity::provider_inventory_checks_distinctness_and_lifecycle_order
}

pub fn check_provider_lifecycle_reason_scalar() {
    let tab = provider_lifecycle_reason_scalar_allowed('\t');
    let newline = provider_lifecycle_reason_scalar_allowed('\n');
    let carriage = provider_lifecycle_reason_scalar_allowed('\r');
    let last_control = provider_lifecycle_reason_scalar_allowed('\u{9f}');
    let next_scalar = provider_lifecycle_reason_scalar_allowed('\u{a0}');
    assert(tab && newline && !carriage && !last_control && next_scalar); // checks provider_lifecycle_reason_scalar_rule with provider_identity::check_provider_lifecycle_reason_scalar in provider_identity::provider_inventory_checks_distinctness_and_lifecycle_order
}

pub fn check_provider_lifecycle_unknown() {
    let empty = provider_lifecycle_state_is_unknown("");
    let present = provider_lifecycle_state_is_unknown("s");
    proof! {
        reveal_strlit("");
        reveal_strlit("s");
    }
    assert(empty && !present); // checks provider_lifecycle_state_rule with provider_identity::check_provider_lifecycle_unknown in provider_identity::provider_inventory_checks_distinctness_and_lifecycle_order
}

}
