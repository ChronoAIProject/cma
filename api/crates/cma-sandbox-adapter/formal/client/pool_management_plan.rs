use cma_sandbox_adapter::management_plan_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn pool_plan_keeps_both_scope_coordinates() {
    proof {
        reveal_strlit("ns"); reveal_strlit("deploy"); reveal_strlit("other");
    }
    let scope = ("ns", "deploy");
    let exact = pool_plan_scope_matches(scope, scope);
    let wrong_namespace = pool_plan_scope_matches(("other", "deploy"), scope);
    let wrong_deployment = pool_plan_scope_matches(("ns", "other"), scope);
    assert(exact && !wrong_namespace && !wrong_deployment); // checks pool_plan_scope_rule with pool_management_plan::pool_plan_keeps_both_scope_coordinates in pool_management_plan::configuration_requires_scope_and_rebuilt_plan
}

pub fn pool_plan_requires_both_scope_and_completed_rebuild() {
    let exact = pool_plan_authority_matches(true, Some(true));
    let wrong_scope = pool_plan_authority_matches(false, Some(true));
    let changed = pool_plan_authority_matches(true, Some(false));
    let skipped = pool_plan_authority_matches(true, None);
    assert(exact && !wrong_scope && !changed && !skipped); // checks pool_plan_authority_rule with pool_management_plan::pool_plan_requires_both_scope_and_completed_rebuild in pool_management_plan::configuration_requires_scope_and_rebuilt_plan
}

pub fn cold_pool_authority_requires_original_template_and_both_matches() {
    proof {
        reveal_strlit("original"); reveal_strlit("other"); reveal_strlit("");
    }
    let exact = pool_cold_authority_matches(true, true, Some("original"), "original");
    let spec = pool_cold_authority_matches(false, true, Some("original"), "original");
    let policy = pool_cold_authority_matches(true, false, Some("original"), "original");
    let replaced = pool_cold_authority_matches(true, true, Some("original"), "other");
    let absent = pool_cold_authority_matches(true, true, None, "original");
    let historical_empty = pool_cold_authority_matches(true, true, None, "");
    assert(exact && !spec && !policy && !replaced && !absent && historical_empty); // checks pool_cold_authority_rule with pool_management_plan::cold_pool_authority_requires_original_template_and_both_matches in pool_management_plan::cold_pool_authority_retains_both_checks_and_template_identity
}

pub fn retained_pool_binding_requires_all_names_digest_and_uids() {
    proof { reveal_strlit("digest"); reveal_strlit("template"); reveal_strlit("pool");
        reveal_strlit("other"); reveal_strlit("");
        reveal_strlit("template-uid"); reveal_strlit("pool-uid"); }
    let expected = ("digest", "template", "pool");
    let uids = ("template-uid", "pool-uid");
    let matches = pool_retained_binding_matches(expected, expected, uids);
    let digest = pool_retained_binding_matches(("other", "template", "pool"), expected, uids);
    let template = pool_retained_binding_matches(("digest", "other", "pool"), expected, uids);
    let pool = pool_retained_binding_matches(("digest", "template", "other"), expected, uids);
    let no_template_uid = pool_retained_binding_matches(expected, expected, ("", "pool-uid"));
    let no_pool_uid = pool_retained_binding_matches(expected, expected, ("template-uid", ""));
    assert(matches && !digest && !template && !pool && !no_template_uid && !no_pool_uid); // checks pool_retained_binding_rule with pool_management_plan::retained_pool_binding_requires_all_names_digest_and_uids in pool_management_plan::retained_pool_binding_checks_each_identity_field
}
pub fn recorded_pool_image_requires_the_original_bootstrap() {
    proof { reveal_strlit("3"); reveal_strlit("1"); reveal_strlit("2"); reveal_strlit("4"); }
    let historical = recorded_pool_image_admission(Some("3"), Some("1"));
    let wrong_bootstrap = recorded_pool_image_admission(Some("3"), Some("2"));
    let missing_bootstrap = recorded_pool_image_admission(Some("3"), None);
    let current_contract = recorded_pool_image_admission(Some("4"), Some("1"));
    let missing_contract = recorded_pool_image_admission(None, Some("1"));
    let ghost admitted = historical == RecordedPoolImageAdmission::AcceptHistorical;
    let ghost refused = wrong_bootstrap == RecordedPoolImageAdmission::RefuseHistorical
        && missing_bootstrap == RecordedPoolImageAdmission::RefuseHistorical;
    let ghost current = current_contract == RecordedPoolImageAdmission::CheckCurrent
        && missing_contract == RecordedPoolImageAdmission::CheckCurrent;
    assert(admitted && refused && current); // checks recorded_pool_image_admission_rule with pool_management_plan::recorded_pool_image_requires_the_original_bootstrap in pool_management_plan::recorded_pool_image_only_accepts_the_historical_pair
}

pub fn current_pool_assignment_requires_an_exact_present_label() {
    proof { reveal_strlit("1"); reveal_strlit("2"); reveal_strlit(""); }
    let matching = current_pool_assignment_label_matches(Some("1"), "1");
    let wrong = current_pool_assignment_label_matches(Some("2"), "1");
    let empty = current_pool_assignment_label_matches(Some(""), "1");
    let missing = current_pool_assignment_label_matches(None, "1");
    assert(matching && !wrong && !empty && !missing); // checks current_pool_assignment_label_rule with pool_management_plan::current_pool_assignment_requires_an_exact_present_label in pool_management_plan::current_pool_assignment_refuses_missing_or_wrong_labels
}

pub fn pool_spec_requires_layout_only_for_full_home() {
    proof { reveal_strlit("2"); reveal_strlit("1"); }
    let ordinary = pool_spec_layout_allowed(false, None, "2");
    let exact = pool_spec_layout_allowed(true, Some("2"), "2");
    let mismatch = pool_spec_layout_allowed(true, Some("1"), "2");
    let missing = pool_spec_layout_allowed(true, None, "2");
    assert(ordinary && exact && !mismatch && !missing); // checks pool_spec_layout_rule with pool_management_plan::pool_spec_requires_layout_only_for_full_home in pool_management_plan::pool_spec_keeps_layout_and_serialized_byte_bound
}

pub fn pool_spec_admits_the_last_encoded_byte() {
    let admitted = pool_spec_bytes_fit(65_536);
    let refused = pool_spec_bytes_fit(65_537);
    assert(admitted && !refused); // checks pool_spec_bytes_rule with pool_management_plan::pool_spec_admits_the_last_encoded_byte in pool_management_plan::pool_spec_keeps_layout_and_serialized_byte_bound
}

pub fn pool_image_uri_checks_whitespace_in_every_position(uri: &str) {
    proof { reveal_strlit(""); }
    let found = pool_image_uri_has_whitespace(uri);
    let empty = pool_image_uri_has_whitespace("");
    let ghost position_with_whitespace = exists |index: int|
        0 <= index < uri@.len() && (#[trigger] uri@[index]).is_whitespace();
    assert((found == position_with_whitespace) && !empty); // checks pool_image_uri_whitespace_rule with pool_management_plan::pool_image_uri_checks_whitespace_in_every_position in pool_management_plan::pool_spec_refuses_uri_whitespace_and_bad_provider_fields
}

pub fn pool_spec_checks_actual_fields_and_skips_only_the_native_seed() {
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        assert("a".spec_bytes().len() == 1) by (compute);
        assert("".spec_bytes().len() == 0) by (compute);
    }
    let fields = PoolSpecFields {
        uri: "", repository: "a", digest_valid: true, cpu_millis: 1_048_576, memory_mib: 1,
        storage_class_valid: true, native_home: true, seed_name_valid: false,
    };
    let native = pool_spec_fields_allowed(fields);
    let legacy_missing_seed = pool_spec_fields_allowed(PoolSpecFields { native_home: false, ..fields });
    let legacy = pool_spec_fields_allowed(PoolSpecFields { native_home: false, seed_name_valid: true, ..fields });
    let wrong_storage = pool_spec_fields_allowed(PoolSpecFields { storage_class_valid: false, ..fields });
    let wrong_cpu = pool_spec_fields_allowed(PoolSpecFields { cpu_millis: 1_048_577, ..fields });
    let wrong_memory = pool_spec_fields_allowed(PoolSpecFields { memory_mib: 0, ..fields });
    let wrong_digest = pool_spec_fields_allowed(PoolSpecFields { digest_valid: false, ..fields });
    assert(native && legacy && !legacy_missing_seed && !wrong_storage && !wrong_cpu && !wrong_memory && !wrong_digest); // checks pool_spec_fields_rule with pool_management_plan::pool_spec_checks_actual_fields_and_skips_only_the_native_seed in pool_management_plan::pool_spec_refuses_uri_whitespace_and_bad_provider_fields
}

pub fn pool_definition_admits_the_last_byte_and_refuses_the_next() {
    let last = pool_definition_fits(131_072);
    let first_refused = pool_definition_fits(131_073);
    assert(last && !first_refused); // checks pool_definition_byte_bound with pool_management_plan::pool_definition_admits_the_last_byte_and_refuses_the_next in pool_management_plan::pool_definition_preserves_wire_bytes_and_read_bound
}

}
