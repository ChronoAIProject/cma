use cma_sandbox_adapter::metric_policy::*;
use vstd::prelude::*;

verus! {

pub fn zero_list_refuses_before_list() {
    let normal = metric_list_allowed(false);
    let zero = metric_list_allowed(true);
    assert(normal && !zero); // checks metric_list_allowed_rule with native_metrics::zero_list_refuses_before_list in native_metrics::metric_census_keeps_exact_owner_scope_and_limits
}

pub fn retained_text_must_be_present_and_nonempty() {
    proof { reveal_strlit(""); reveal_strlit("opaque"); }
    let exact = metric_nonempty(Some("opaque"));
    let empty = metric_nonempty(Some(""));
    let missing = metric_nonempty(None);
    assert(exact && !empty && !missing); // checks metric_nonempty_rule with native_metrics::retained_text_must_be_present_and_nonempty in native_metrics::metric_observation_keeps_original_resource_and_incarnation_checks
}

pub fn provider_identity_must_match_the_actual_text() {
    proof { reveal_strlit("member"); reveal_strlit("other"); }
    let exact = metric_exact_text(Some("member"), "member");
    let foreign = metric_exact_text(Some("other"), "member");
    let missing = metric_exact_text(None, "member");
    assert(exact && !foreign && !missing); // checks metric_exact_text_rule with native_metrics::provider_identity_must_match_the_actual_text in native_metrics::metric_census_keeps_exact_owner_scope_and_limits
}

pub fn generation_must_match_and_be_nonzero() {
    proof { reveal_strlit("0"); reveal_strlit("1"); reveal_strlit("other"); reveal_strlit("sandbox"); }
    let exact = metric_assignment(Some("sandbox"), "sandbox", Some("1"), "1");
    let zero = metric_assignment(Some("sandbox"), "sandbox", Some("0"), "0");
    let stale = metric_assignment(Some("sandbox"), "sandbox", Some("0"), "1");
    let foreign = metric_assignment(Some("other"), "sandbox", Some("1"), "1");
    assert(exact && !zero && !stale && !foreign); // checks metric_assignment_rule with native_metrics::generation_must_match_and_be_nonzero in native_metrics::metric_observation_keeps_original_resource_and_incarnation_checks
}

pub fn id_and_restart_count_are_both_required() {
    proof { reveal_strlit("opaque"); }
    let exact = metric_incarnation(Some("opaque"), Some(0));
    let no_id = metric_incarnation(None, Some(0));
    let no_count = metric_incarnation(Some("opaque"), None);
    assert(exact && !no_id && !no_count); // checks metric_incarnation_rule with native_metrics::id_and_restart_count_are_both_required in native_metrics::metric_observation_keeps_original_resource_and_incarnation_checks
}

pub fn extra_containers_cannot_supply_runtime_limits() {
    proof { reveal_strlit("other"); reveal_strlit("runtime"); }
    let exact = metric_single_runtime(1, Some("runtime"));
    let ambiguous = metric_single_runtime(2, Some("runtime"));
    let foreign = metric_single_runtime(1, Some("other"));
    assert(exact && !ambiguous && !foreign); // checks metric_single_runtime_rule with native_metrics::extra_containers_cannot_supply_runtime_limits in native_metrics::metric_observation_keeps_original_resource_and_incarnation_checks
}

pub fn named_home_volume_is_exact() {
    proof { reveal_strlit("home"); reveal_strlit("other"); }
    let exact = metric_home_name("home");
    let foreign = metric_home_name("other");
    assert(exact && !foreign); // checks metric_home_name_rule with native_metrics::named_home_volume_is_exact in native_metrics::metric_census_keeps_exact_owner_scope_and_limits
}

pub fn home_volume_binds_the_retained_claim() {
    proof { reveal_strlit("claim"); reveal_strlit("home"); reveal_strlit("other"); }
    let exact = metric_home_volume("home", Some("claim"), "claim");
    let foreign = metric_home_volume("home", Some("other"), "claim");
    let missing = metric_home_volume("home", None, "claim");
    let other = metric_home_volume("other", Some("claim"), "claim");
    assert(exact && !foreign && !missing && !other); // checks metric_home_volume_rule with native_metrics::home_volume_binds_the_retained_claim in native_metrics::metric_observation_keeps_original_resource_and_incarnation_checks
}

pub fn only_one_exact_native_controller() {
    proof { reveal_strlit("Pod"); reveal_strlit("Sandbox"); reveal_strlit("agents.x-k8s.io/v1beta1"); reveal_strlit("v1"); }
    let exact = metric_sandbox_owner(1, "Sandbox", "agents.x-k8s.io/v1beta1", Some(true));
    let duplicate = metric_sandbox_owner(2, "Sandbox", "agents.x-k8s.io/v1beta1", Some(true));
    let no_controller = metric_sandbox_owner(1, "Sandbox", "agents.x-k8s.io/v1beta1", None);
    let wrong_api = metric_sandbox_owner(1, "Sandbox", "v1", Some(true));
    let wrong_kind = metric_sandbox_owner(1, "Pod", "agents.x-k8s.io/v1beta1", Some(true));
    assert(exact && !duplicate && !no_controller && !wrong_api && !wrong_kind); // checks metric_sandbox_owner_rule with native_metrics::only_one_exact_native_controller in native_metrics::metric_census_keeps_exact_owner_scope_and_limits
}

pub fn volume_namespace_uid_and_name_must_match() {
    proof { reveal_strlit("fixture"); reveal_strlit("id"); reveal_strlit("name"); reveal_strlit("other"); }
    let exact = metric_pvc_scope(Some("fixture"), "fixture", "id", "id", "name", "name");
    let wrong_scope = metric_pvc_scope(Some("other"), "fixture", "id", "id", "name", "name");
    let wrong_id = metric_pvc_scope(Some("fixture"), "fixture", "other", "id", "name", "name");
    let wrong_name = metric_pvc_scope(Some("fixture"), "fixture", "id", "id", "other", "name");
    assert(exact && !wrong_scope && !wrong_id && !wrong_name); // checks metric_pvc_scope_rule with native_metrics::volume_namespace_uid_and_name_must_match in native_metrics::metric_census_keeps_exact_owner_scope_and_limits
}

pub fn only_positive_finite_metric_values() {
    let smallest = metric_positive_finite(1);
    let zero = metric_positive_finite(0);
    let largest = metric_positive_finite(0x7fef_ffff_ffff_ffff);
    let infinity = metric_positive_finite(0x7ff0_0000_0000_0000);
    let negative = metric_positive_finite(0xbff0_0000_0000_0000);
    assert(smallest && largest && !zero && !infinity && !negative); // checks metric_positive_finite_rule with native_metrics::only_positive_finite_metric_values in native_metrics::metric_observation_keeps_original_resource_and_incarnation_checks
}

pub fn only_a_successful_runtime_read_replaces_the_home_runtime() {
    let omitted = metric_runtime_outcome(Some(3u8), None::<Result<Result<u8, u8>, u8>>);
    let success = metric_runtime_outcome(None, Some(Ok::<_, u8>(Ok::<_, u8>(17u8))));
    let refused = metric_runtime_outcome(Some(3u8), Some(Ok::<_, u8>(Err(7u8))));
    let timed_out = metric_runtime_outcome(Some(3u8), Some(Err::<Result<u8, u8>, _>(9u8)));
    assert(omitted == Some(3u8) && success == Some(17u8) && refused.is_none() && timed_out.is_none()); // checks metric_runtime_outcome_rule with native_metrics::only_a_successful_runtime_read_replaces_the_home_runtime in native_metrics::metric_identity_retains_home_on_runtime_refusal
}

pub fn only_a_failed_candidate_increments_the_unproven_count() {
    let admitted = metric_candidate_outcome(Ok::<_, u8>(19u8));
    let rejected = metric_candidate_outcome(Err::<u8, _>(4u8));
    assert(admitted == (Some(19u8), 0u64) && rejected == (None, 1u64)); // checks metric_candidate_outcome_rule with native_metrics::only_a_failed_candidate_increments_the_unproven_count in native_metrics::metric_census_preserves_mixed_page_and_provider_failure
}

pub fn metric_suffixes_keep_their_exact_prefix_and_scale() {
    let ki = metric_quantity_scale(&[50, 75, 105]);
    let mi = metric_quantity_scale(&[49, 46, 53, 77, 105]);
    let gi = metric_quantity_scale(&[50, 71, 105]);
    let ti = metric_quantity_scale(&[50, 84, 105]);
    let milli = metric_quantity_scale(&[50, 48, 109]);
    let kilo = metric_quantity_scale(&[50, 107]);
    let mega = metric_quantity_scale(&[50, 77]);
    let giga = metric_quantity_scale(&[50, 71]);
    let bare = metric_quantity_scale(&[50, 101, 51]);
    let typo = metric_quantity_scale(&[50, 109, 105]);
    let empty = metric_quantity_scale(&[]);
    assert(ki == (1, 1_024, 1) && mi == (3, 1_048_576, 1) && gi == (1, 1_073_741_824, 1) && ti == (1, 1_099_511_627_776, 1) && milli == (2, 1, 1_000) && kilo == (1, 1_000, 1) && mega == (1, 1_000_000, 1) && giga == (1, 1_000_000_000, 1) && bare == (3, 1, 1) && typo == (3, 1, 1) && empty == (0, 1, 1)); // checks metric_quantity_scale_rule with native_metrics::metric_suffixes_keep_their_exact_prefix_and_scale in metric_observation::tests::limits_preserve_units_and_refuse_unknown_denominators
}

}
