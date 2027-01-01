use cma_sandbox_adapter::{
    hosted_provider_endpoint_policy::ProviderMutationRoute,
    hosted_provider_http_policy::*,
    hosted_reply_policy::HostedFailureClass,
};
use vstd::prelude::*;

verus! {

pub fn declared_bound() {
    let exact = control_body_length_allowed(Some(4_096), 4_096);
    let excess = control_body_length_allowed(Some(4_097), 4_096);
    let absent = control_body_length_allowed(None, 4_096);
    assert(exact && !excess && absent); // checks control_body_length_rule with provider_control_http::declared_bound in provider_control_http::control_response_preserves_status_and_boundaries
}

pub fn chunk_bound() {
    let exact = control_body_chunk_allowed(4_095, 1, 4_096);
    let excess = control_body_chunk_allowed(4_095, 2, 4_096);
    let saturated = control_body_chunk_allowed(4_097, 0, 4_096);
    assert(exact && !excess && saturated); // checks control_body_chunk_rule with provider_control_http::chunk_bound in provider_control_http::control_response_preserves_status_and_boundaries
}

pub fn actual_status() {
    let accepted = control_http_status(200);
    let limited = control_http_status(429);
    let unavailable = control_http_status(503);
    let refused = control_http_status(400);
    assert(accepted == ControlStatus::Success && limited == ControlStatus::Unavailable && unavailable == ControlStatus::Unavailable && refused == ControlStatus::Rejected); // checks control_http_status_rule with provider_control_http::actual_status in provider_control_http::control_response_preserves_status_and_boundaries
}

pub fn original_checkout() {
    let open = checkout_refusal_code(ProviderMutationRoute::OpenComplete);
    let purge = checkout_refusal_code(ProviderMutationRoute::PurgeSlot("agent"));
    let stop = checkout_refusal_code(ProviderMutationRoute::Stop);
    assert(open is Some && open->Some_0@ == "agent_worktree_checkout_retained"@ && purge is Some && purge->Some_0@ == "agent_purge_checkout_retained"@ && stop is None); // checks checkout_refusal_code_rule with provider_control_http::original_checkout in provider_control_http::mutation_failure_uses_the_original_status_tag_and_retry_flag
}

pub fn guarded_status() {
    let terminal = mutation_failure_status_allowed(400);
    let retryable = mutation_failure_status_allowed(503);
    let other = mutation_failure_status_allowed(409);
    assert(terminal && retryable && !other); // checks mutation_failure_status_rule with provider_control_http::guarded_status in provider_control_http::mutation_failure_uses_the_original_status_tag_and_retry_flag
}

pub fn guarded_disposition() {
    let conflict = mutation_http_failure(400, "failure", "mutation_authority_conflict", "detail", false, false, None);
    let wrong_flag = mutation_http_failure(400, "failure", "mutation_authority_conflict", "detail", true, false, None);
    let wrong_tag = mutation_http_failure(400, "error", "mutation_authority_conflict", "detail", false, false, None);
    let retry = mutation_http_failure(503, "failure", "in_progress", "detail", true, false, None);
    assert(conflict == MutationFailureRoute::ExactConflict && wrong_flag == MutationFailureRoute::None && wrong_tag == MutationFailureRoute::None && retry == MutationFailureRoute::Classified(HostedFailureClass::Unavailable)); // checks mutation_http_failure_rule with provider_control_http::guarded_disposition in provider_control_http::mutation_failure_uses_the_original_status_tag_and_retry_flag
}

pub fn discard_identity() {
    let expected = ("operation", "workspace", "name", 4u64);
    let exact = workspace_discard_matches(expected, expected);
    let different_fence = workspace_discard_matches(expected, ("operation", "workspace", "name", 5u64));
    let different_name = workspace_discard_matches(expected, ("operation", "workspace", "other", 4u64));
    assert(exact && !different_fence && !different_name); // checks workspace_discard_rule with provider_control_http::discard_identity in provider_control_http::workspace_discard_matches_every_original_field
}

}
