use cma_sandbox_adapter::native_runtime_upgrade_policy::*;
use vstd::prelude::*;

verus! {

pub fn runtime_upgrade_only_same_generation_requires_original_digest() {
    proof {
        reveal_strlit("uid"); reveal_strlit("image"); reveal_strlit("request");
        reveal_strlit("other");
    }
    let retained = ("uid", 2, "image", "request");
    let same = runtime_upgrade_readback_matches((Some("uid"), 2, Some("image"), Some("request")), retained);
    let changed = runtime_upgrade_readback_matches((Some("uid"), 2, Some("image"), Some("other")), retained);
    let missing = runtime_upgrade_readback_matches((Some("uid"), 2, Some("image"), None), retained);
    let later = runtime_upgrade_readback_matches((Some("uid"), 3, Some("image"), None), retained);
    let earlier = runtime_upgrade_readback_matches((Some("uid"), 1, Some("image"), Some("request")), retained);
    let wrong_uid = runtime_upgrade_readback_matches((Some("other"), 3, Some("image"), Some("request")), retained);
    let wrong_image = runtime_upgrade_readback_matches((Some("uid"), 3, Some("other"), Some("request")), retained);
    assert(same && !changed && !missing && later && !earlier && !wrong_uid && !wrong_image); // checks runtime_upgrade_readback_rule with native_runtime_upgrade::runtime_upgrade_only_same_generation_requires_original_digest in native_runtime_upgrade::native_upgrade_member_readback_checks_same_generation_evidence
}

pub fn runtime_upgrade_request_routes_both_historical_journal_values_and_current_contract() {
    proof {
        reveal_strlit("3"); reveal_strlit("4"); reveal_strlit("true");
        reveal_strlit("false"); reveal_strlit("image"); reveal_strlit("foreign");
    }
    let same = runtime_upgrade_request_check(("image", 2, "4", None), ("image", 2, 1, None), "4");
    let later = runtime_upgrade_request_check(("image", 3, "4", None), ("image", 2, 1, None), "4");
    let old = runtime_upgrade_request_check(("image", 1, "4", None), ("image", 2, 1, None), "4");
    let changed = runtime_upgrade_request_check(("foreign", 3, "4", None), ("image", 2, 1, None), "4");
    let enabled = runtime_upgrade_request_check(("image", 2, "3", Some("true")), ("image", 2, 2, Some(true)), "4");
    let disabled = runtime_upgrade_request_check(("image", 2, "3", Some("false")), ("image", 2, 2, Some(false)), "4");
    let wrong_setting = runtime_upgrade_request_check(("image", 2, "3", Some("false")), ("image", 2, 2, Some(true)), "4");
    let missing_setting = runtime_upgrade_request_check(("image", 3, "3", None), ("image", 2, 2, Some(false)), "4");
    let wrong_version = runtime_upgrade_request_check(("image", 2, "4", Some("true")), ("image", 2, 2, Some(true)), "4");
    let current = runtime_upgrade_request_check(("image", 2, "4", None), ("image", 2, 3, Some(true)), "4");
    let unexpected_setting = runtime_upgrade_request_check(("image", 3, "4", Some("false")), ("image", 2, 3, Some(false)), "4");
    let stale_contract = runtime_upgrade_request_check(("image", 2, "3", None), ("image", 2, 3, Some(true)), "4");
    let unknown_version = runtime_upgrade_request_check(("image", 3, "4", None), ("image", 2, 4, Some(true)), "4");
    assert(same is CompareOriginalRequest && later is AcceptLaterGeneration && old is Refuse && changed is Refuse && enabled is CompareOriginalRequest && disabled is CompareOriginalRequest && wrong_setting is Refuse && missing_setting is Refuse && wrong_version is Refuse && current is CompareOriginalRequest && unexpected_setting is Refuse && stale_contract is Refuse && unknown_version is Refuse); // checks runtime_upgrade_request_check_rule with native_runtime_upgrade::runtime_upgrade_request_routes_both_historical_journal_values_and_current_contract in native_runtime_upgrade::native_upgrade_request_check_preserves_historical_policy_and_digest_precedence
}

pub fn runtime_upgrade_retained_policy_requires_a_version_and_native_home() {
    proof { reveal_strlit("9"); reveal_strlit(""); }
    let unversioned = runtime_upgrade_envelope_matches(1, None, true);
    let historical = runtime_upgrade_envelope_matches(2, Some("9"), true);
    let current = runtime_upgrade_envelope_matches(3, Some("9"), true);
    let historical_missing = runtime_upgrade_envelope_matches(2, None, true);
    let wrong = runtime_upgrade_envelope_matches(1, Some("9"), true);
    let foreign = runtime_upgrade_envelope_matches(3, Some("9"), false);
    let empty = runtime_upgrade_envelope_matches(3, Some(""), true);
    let unknown = runtime_upgrade_envelope_matches(4, Some("9"), true);
    assert(unversioned && historical && current && !historical_missing && !wrong && !foreign && !empty && !unknown); // checks runtime_upgrade_envelope_rule with native_runtime_upgrade::runtime_upgrade_retained_policy_requires_a_version_and_native_home in native_runtime_upgrade::native_upgrade_lineage_requires_the_original_home_and_predecessor
}

pub fn runtime_upgrade_lineage_requires_original_home_and_forward_generation() {
    proof { reveal_strlit("origin"); reveal_strlit("other"); reveal_strlit("image"); }
    let origin = ("origin", "origin");
    let generations = (1, 1, 2);
    let valid = (true, true);
    let first = (None, "image", "image");
    let original = runtime_upgrade_lineage_matches(origin, generations, valid, first);
    let foreign = runtime_upgrade_lineage_matches(("other", "origin"), generations, valid, first);
    let old = runtime_upgrade_lineage_matches(origin, (1, 0, 2), valid, first);
    let same = runtime_upgrade_lineage_matches(origin, (1, 2, 2), valid, first);
    let predecessor = runtime_upgrade_lineage_matches(origin, generations, (false, true), first);
    let successor = runtime_upgrade_lineage_matches(origin, generations, (true, false), first);
    let image = runtime_upgrade_lineage_matches(origin, generations, valid, (None, "other", "image"));
    let linked = runtime_upgrade_lineage_matches(origin, generations, valid, (Some(true), "other", "image"));
    let corrupt = runtime_upgrade_lineage_matches(origin, generations, valid, (Some(false), "other", "image"));
    assert(original && !foreign && !old && !same && !predecessor && !successor && !image && linked && !corrupt); // checks runtime_upgrade_lineage_rule with native_runtime_upgrade::runtime_upgrade_lineage_requires_original_home_and_forward_generation in native_runtime_upgrade::native_upgrade_lineage_requires_the_original_home_and_predecessor
}

pub fn runtime_upgrade_operation_limit_includes_one_through_128_bytes() {
    let empty = runtime_upgrade_operation_fits(&[]);
    let first = runtime_upgrade_operation_fits(&[0; 1]);
    let exact = runtime_upgrade_operation_fits(&[0; 128]);
    let excess = runtime_upgrade_operation_fits(&[0; 129]);
    assert(!empty && first && exact && !excess); // checks runtime_upgrade_operation_size_rule with native_runtime_upgrade::runtime_upgrade_operation_limit_includes_one_through_128_bytes in native_runtime_upgrade::native_upgrade_shape_limits_are_measured_in_bytes
}

pub fn runtime_upgrade_annotation_limit_includes_8192_bytes() {
    let exact = runtime_upgrade_annotation_fits(&[0; 8192]);
    let excess = runtime_upgrade_annotation_fits(&[0; 8193]);
    assert(exact && !excess); // checks runtime_upgrade_annotation_size_rule with native_runtime_upgrade::runtime_upgrade_annotation_limit_includes_8192_bytes in native_runtime_upgrade::native_upgrade_shape_limits_are_measured_in_bytes
}

pub fn historical_request_requires_the_original_sandbox_and_generation() {
    proof {
        reveal_strlit("3"); reveal_strlit("4"); reveal_strlit("original"); reveal_strlit("other");
    }
    let retained = ("original", 5);
    let equal = stopped_historical_request_matches(("3", "original", 5), retained);
    let later = stopped_historical_request_matches(("3", "original", 6), retained);
    let old = stopped_historical_request_matches(("3", "original", 4), retained);
    let wrong_sandbox = stopped_historical_request_matches(("3", "other", 5), retained);
    let wrong_contract = stopped_historical_request_matches(("4", "original", 5), retained);
    assert(equal && later && !old && !wrong_sandbox && !wrong_contract); // checks stopped_historical_request_rule with native_runtime_upgrade::historical_request_requires_the_original_sandbox_and_generation in native_runtime_upgrade::stopped_runtime_still_requires_the_original_request
}

pub fn historical_evidence_requires_both_original_digests() {
    proof {
        reveal_strlit("fingerprint"); reveal_strlit("member"); reveal_strlit("other");
    }
    let retained = ("fingerprint", "member");
    let same = stopped_historical_evidence_matches(("fingerprint", Some("member")), retained);
    let missing = stopped_historical_evidence_matches(("fingerprint", None), retained);
    let wrong_fingerprint = stopped_historical_evidence_matches(("other", Some("member")), retained);
    let wrong_digest = stopped_historical_evidence_matches(("fingerprint", Some("other")), retained);
    assert(same && !missing && !wrong_fingerprint && !wrong_digest); // checks stopped_historical_evidence_rule with native_runtime_upgrade::historical_evidence_requires_both_original_digests in native_runtime_upgrade::stopped_runtime_still_requires_the_original_request
}

pub fn retired_policy_requires_native_home_and_no_external_template_dependency() {
    let native = retired_policy_candidate(true, false, false);
    let depends_on_template = retired_policy_candidate(true, false, true);
    let static_network = retired_policy_candidate(true, true, true);
    let legacy_home = retired_policy_candidate(false, true, false);
    assert(native && !depends_on_template && static_network && !legacy_home); // checks retired_policy_candidate_rule with native_runtime_upgrade::retired_policy_requires_native_home_and_no_external_template_dependency in native_runtime_upgrade::retired_policy_refuses_legacy_home_or_an_external_template
}

}
