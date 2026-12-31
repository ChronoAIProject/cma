use cma_sandbox_adapter::allocation_dispatch_policy::*;
use cma_sandbox_adapter::CreateDisposition;
use vstd::prelude::*;

verus! {

pub fn provider_observation_requires_exact_name_and_namespace() {
    proof { reveal_strlit("name"); reveal_strlit("namespace"); reveal_strlit("other"); }
    let exact = allocation_observed_identity_matches("name", Some("namespace"), "name", "namespace");
    let wrong_name = allocation_observed_identity_matches("other", Some("namespace"), "name", "namespace");
    let wrong_namespace = allocation_observed_identity_matches("name", Some("other"), "name", "namespace");
    let missing_namespace = allocation_observed_identity_matches("name", None, "name", "namespace");
    assert(exact && !wrong_name && !wrong_namespace && !missing_namespace); // checks allocation_observed_identity_rule with native_allocation_dispatch::provider_observation_requires_exact_name_and_namespace in native_allocation_dispatch::provider_observation_preserves_original_identity
}

pub fn provider_marker_must_match_and_be_present() {
    proof { reveal_strlit("marker"); reveal_strlit("other"); }
    let exact = allocation_observed_marker_matches(Some("marker"), "marker");
    let wrong = allocation_observed_marker_matches(Some("other"), "marker");
    let missing = allocation_observed_marker_matches(None, "marker");
    assert(exact && !wrong && !missing); // checks allocation_observed_marker_rule with native_allocation_dispatch::provider_marker_must_match_and_be_present in native_allocation_dispatch::provider_observation_preserves_original_identity
}

pub fn provider_observation_requires_a_nonempty_uid() {
    proof { reveal_strlit("uid"); reveal_strlit(""); }
    let exact = allocation_observed_uid(Some("uid"));
    let empty = allocation_observed_uid(Some(""));
    let missing = allocation_observed_uid(None);
    assert(exact == Some("uid") && empty.is_none() && missing.is_none()); // checks allocation_observed_uid_rule with native_allocation_dispatch::provider_observation_requires_a_nonempty_uid in native_allocation_dispatch::provider_observation_preserves_original_identity
}

pub fn provider_resource_version_must_be_nonempty_and_nonzero() {
    proof { reveal_strlit("7"); reveal_strlit("0"); reveal_strlit(""); }
    let exact = allocation_observed_resource_version(Some("7"));
    let zero = allocation_observed_resource_version(Some("0"));
    let empty = allocation_observed_resource_version(Some(""));
    let missing = allocation_observed_resource_version(None);
    assert(exact == Some("7") && zero.is_none() && empty.is_none() && missing.is_none()); // checks allocation_observed_resource_version_rule with native_allocation_dispatch::provider_resource_version_must_be_nonempty_and_nonzero in native_allocation_dispatch::provider_observation_preserves_original_identity
}

pub fn provider_observation_respects_a_recorded_uid() {
    proof { reveal_strlit("uid"); reveal_strlit("other"); }
    let exact = allocation_observed_uid_matches(Some("uid"), "uid");
    let rebound = allocation_observed_uid_matches(Some("other"), "uid");
    let unrecorded = allocation_observed_uid_matches(None, "uid");
    assert(exact && !rebound && unrecorded); // checks allocation_observed_uid_matches_rule with native_allocation_dispatch::provider_observation_respects_a_recorded_uid in native_allocation_dispatch::provider_observation_preserves_original_identity
}

pub fn terminal_post_reports_only_explicit_refusal_as_refused() {
    let refused = allocation_terminal_refused(CreateDisposition::Refused);
    let not_sent = allocation_terminal_refused(CreateDisposition::NotSent);
    let applied = allocation_terminal_refused(CreateDisposition::Applied);
    let unanswered = allocation_terminal_refused(CreateDisposition::Unanswered);
    assert(refused && !not_sent && !applied && !unanswered); // checks allocation_terminal_refused_rule with native_allocation_dispatch::terminal_post_reports_only_explicit_refusal_as_refused in native_allocation_dispatch::post_replays_only_proved_unsent_and_never_resends_after_an_unknown_result
}

}
