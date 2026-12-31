use cma_runtime_wire::agent::AgentOpenRequest;
use cma_sandbox_adapter::provider_tool_policy::{
    provider_tool_input, provider_tool_scope_matches, same_agent_open_request, ProviderToolScope,
};
use vstd::prelude::*;

verus! {

spec fn optional_text_agrees(left: Option<String>, right: Option<String>) -> bool {
    if left is Some && right is Some {
        left->Some_0@ == right->Some_0@
    } else {
        left is None && right is None
    }
}

spec fn exact_open(left: &AgentOpenRequest, right: &AgentOpenRequest) -> bool {
    &&& left.operation_id@ == right.operation_id@
    &&& left.request_sha256@ == right.request_sha256@
    &&& optional_text_agrees(left.resume_conversation, right.resume_conversation)
    &&& optional_text_agrees(left.options.model, right.options.model)
    &&& left.options.reasoning_effort == right.options.reasoning_effort
    &&& left.options.permission == right.options.permission
    &&& left.options.own_credential == right.options.own_credential
    &&& left.options.isolated_agent == right.options.isolated_agent
    &&& left.options.working_directory@ == right.options.working_directory@
    &&& left.options.home_directory@ == right.options.home_directory@
    &&& left.options.slot.0@ == right.options.slot.0@
}

pub fn check_provider_tool_scope(bound: ProviderToolScope<'_>, requested: ProviderToolScope<'_>) {
    let ghost exact = bound.runtime@ == requested.runtime@
        && bound.sandbox@ == requested.sandbox@
        && bound.fence == requested.fence
        && bound.generation == requested.generation
        && exact_open(bound.request, requested.request);
    let agrees = provider_tool_scope_matches(bound, requested);
    assert(agrees == exact); // checks provider_tool_scope_rule with check_provider_tool_scope in hosted_provider_tools::provider_tool_scope_preserves_all_wire_request_fields
}

pub fn check_same_agent_open_request(left: &AgentOpenRequest, right: &AgentOpenRequest) {
    let agrees = same_agent_open_request(left, right);
    assert(agrees == exact_open(left, right)); // checks same_agent_open_request_rule with check_same_agent_open_request in hosted_provider_tools::provider_tool_scope_preserves_all_wire_request_fields
}

pub fn check_optional_open_text(left: &AgentOpenRequest, right: &AgentOpenRequest)
    requires
        left.operation_id@ == right.operation_id@,
        left.request_sha256@ == right.request_sha256@,
        left.options == right.options,
{
    let agrees = same_agent_open_request(left, right);
    assert(agrees == optional_text_agrees(left.resume_conversation, right.resume_conversation)); // checks same_optional_open_text_rule with check_optional_open_text in hosted_provider_tools::provider_tool_scope_preserves_all_wire_request_fields
}

pub fn check_provider_tool_input(value: Option<u64>) {
    let result = provider_tool_input(value);
    let none = provider_tool_input::<u64>(None);
    let present = provider_tool_input(Some(7u64));
    assert((result is Ok) == (value is Some) && (result is Ok ==> result->Ok_0 == value->Some_0)); // checks provider_tool_input_rule with check_provider_tool_input in hosted_provider_tools::tool_resolution_checks_scope_before_exchange
    assert(none is Err && present is Ok && present->Ok_0 == 7u64);
}

}
