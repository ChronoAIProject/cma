use cma_runtime_wire::agent::{AgentOpenRequest, PermissionLevel, ReasoningEffort};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_tool_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderToolScope<'a> {
    pub runtime: &'a str,
    pub request: &'a AgentOpenRequest,
    pub fence: u64,
    pub sandbox: &'a str,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_scope_rule(bound, requested, result)))]
pub fn provider_tool_scope_matches(
    bound: ProviderToolScope<'_>,
    requested: ProviderToolScope<'_>,
) -> bool {
    bound.runtime == requested.runtime
        && same_agent_open_request(bound.request, requested.request)
        && bound.fence == requested.fence
        && bound.sandbox == requested.sandbox
        && bound.generation == requested.generation
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_agent_open_request_rule(left, right, result)))]
pub fn same_agent_open_request(left: &AgentOpenRequest, right: &AgentOpenRequest) -> bool {
    let left_options = &left.options;
    let right_options = &right.options;
    left.operation_id.as_str() == right.operation_id.as_str()
        && left.request_sha256.as_str() == right.request_sha256.as_str()
        && same_optional_open_text(&left.resume_conversation, &right.resume_conversation)
        && same_optional_open_text(&left_options.model, &right_options.model)
        && matches!(
            (
                left_options.reasoning_effort,
                right_options.reasoning_effort
            ),
            (ReasoningEffort::Minimal, ReasoningEffort::Minimal)
                | (ReasoningEffort::Low, ReasoningEffort::Low)
                | (ReasoningEffort::Medium, ReasoningEffort::Medium)
                | (ReasoningEffort::High, ReasoningEffort::High)
                | (ReasoningEffort::XHigh, ReasoningEffort::XHigh)
        )
        && matches!(
            (left_options.permission, right_options.permission),
            (PermissionLevel::Guarded, PermissionLevel::Guarded)
                | (PermissionLevel::Autonomous, PermissionLevel::Autonomous)
        )
        && left_options.own_credential == right_options.own_credential
        && left_options.isolated_agent == right_options.isolated_agent
        && left_options.working_directory.as_str() == right_options.working_directory.as_str()
        && left_options.home_directory.as_str() == right_options.home_directory.as_str()
        && left_options.slot.0.as_str() == right_options.slot.0.as_str()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_optional_open_text_rule(left, right, result)))]
fn same_optional_open_text(left: &Option<String>, right: &Option<String>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.as_str() == right.as_str(),
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_input_rule(value, result)))]
pub fn provider_tool_input<T>(value: Option<T>) -> Result<T, ()> {
    match value {
        Some(value) => Ok(value),
        None => Err(()),
    }
}
