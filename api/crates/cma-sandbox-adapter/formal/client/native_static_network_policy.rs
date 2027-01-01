use cma_sandbox_adapter::static_network_policy_rules::*;
use vstd::prelude::*;

verus! {

pub fn provider_policy_identity_includes_scope_ownership_and_versions() {
    proof { reveal_strlit("name"); reveal_strlit("namespace"); reveal_strlit("foreign"); reveal_strlit("uid"); reveal_strlit("0"); reveal_strlit(""); }
    let exact = static_network_policy_identity_matches("name", "name", Some("namespace"), Some("namespace"), false, Some("uid"), Some("0"), false);
    let wrong_name = static_network_policy_identity_matches("foreign", "name", Some("namespace"), Some("namespace"), false, Some("uid"), Some("0"), false);
    let wrong_namespace = static_network_policy_identity_matches("name", "name", Some("foreign"), Some("namespace"), false, Some("uid"), Some("0"), false);
    let deleting = static_network_policy_identity_matches("name", "name", Some("namespace"), Some("namespace"), true, Some("uid"), Some("0"), false);
    let controlled = static_network_policy_identity_matches("name", "name", Some("namespace"), Some("namespace"), false, Some("uid"), Some("0"), true);
    let missing_uid = static_network_policy_identity_matches("name", "name", Some("namespace"), Some("namespace"), false, None, Some("0"), false);
    let empty_version = static_network_policy_identity_matches("name", "name", Some("namespace"), Some("namespace"), false, Some("uid"), Some(""), false);
    assert(exact && !wrong_name && !wrong_namespace && !deleting && !controlled && !missing_uid && !empty_version); // checks static_network_policy_identity_rule with native_static_network_policy::provider_policy_identity_includes_scope_ownership_and_versions in native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
}

pub fn every_requested_label_or_annotation_keeps_its_exact_value() {
    proof { reveal_strlit("desired"); reveal_strlit("other"); }
    let exact = static_network_policy_value_matches(Some("desired"), "desired");
    let changed = static_network_policy_value_matches(Some("other"), "desired");
    let missing = static_network_policy_value_matches(None, "desired");
    assert(exact && !changed && !missing); // checks static_network_policy_value_rule with native_static_network_policy::every_requested_label_or_annotation_keeps_its_exact_value in native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
}

pub fn every_structural_policy_observation_must_match() {
    let exact = static_network_policy_rules_match(true, true, true, true);
    let selector = static_network_policy_rules_match(false, true, true, true);
    let types = static_network_policy_rules_match(true, false, true, true);
    let ingress = static_network_policy_rules_match(true, true, false, true);
    let egress = static_network_policy_rules_match(true, true, true, false);
    assert(exact && !selector && !types && !ingress && !egress); // checks static_network_policy_rules_match_rule with native_static_network_policy::every_structural_policy_observation_must_match in native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
}

pub fn reflector_admits_only_the_original_namespace_and_deployment() {
    proof { reveal_strlit("namespace"); reveal_strlit("owner"); reveal_strlit("foreign"); }
    let exact = static_network_policy_cached_identity(Some("namespace"), "namespace", Some("owner"), "owner", false);
    let wrong_namespace = static_network_policy_cached_identity(Some("foreign"), "namespace", Some("owner"), "owner", false);
    let wrong_owner = static_network_policy_cached_identity(Some("namespace"), "namespace", Some("foreign"), "owner", false);
    let controlled = static_network_policy_cached_identity(Some("namespace"), "namespace", Some("owner"), "owner", true);
    assert(exact && !wrong_namespace && !wrong_owner && !controlled); // checks static_network_policy_cached_identity_rule with native_static_network_policy::reflector_admits_only_the_original_namespace_and_deployment in native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
}

pub fn only_a_live_equal_policy_can_satisfy_the_cache_path() {
    let exact = static_network_policy_cache_matches(false, true, true);
    let ingress_drift = static_network_policy_cache_matches(false, false, true);
    let egress_drift = static_network_policy_cache_matches(false, true, false);
    let drift = static_network_policy_cache_matches(false, false, false);
    let deleting = static_network_policy_cache_matches(true, true, true);
    assert(exact && !ingress_drift && !egress_drift && !drift && !deleting); // checks static_network_policy_cache_matches_rule with native_static_network_policy::only_a_live_equal_policy_can_satisfy_the_cache_path in native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
}

}
