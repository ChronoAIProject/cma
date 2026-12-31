verus! {

pub open spec fn same_optional_open_text_rule(left: &Option<String>, right: &Option<String>, result: bool) -> bool {
    result == match (left, right) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn same_agent_open_request_rule(left: &AgentOpenRequest, right: &AgentOpenRequest, result: bool) -> bool {
    result == {
        &&& left.operation_id@ == right.operation_id@
        &&& left.request_sha256@ == right.request_sha256@
        &&& same_optional_open_text_rule(&left.resume_conversation, &right.resume_conversation, true)
        &&& same_optional_open_text_rule(&left.options.model, &right.options.model, true)
        &&& left.options.reasoning_effort == right.options.reasoning_effort
        &&& left.options.permission == right.options.permission
        &&& left.options.own_credential == right.options.own_credential
        &&& left.options.isolated_agent == right.options.isolated_agent
        &&& left.options.working_directory@ == right.options.working_directory@
        &&& left.options.home_directory@ == right.options.home_directory@
        &&& left.options.slot.0@ == right.options.slot.0@
    }
}

pub open spec fn provider_tool_scope_rule(bound: ProviderToolScope, requested: ProviderToolScope, result: bool) -> bool {
    result == {
        &&& bound.runtime@ == requested.runtime@
        &&& same_agent_open_request_rule(bound.request, requested.request, true)
        &&& bound.fence == requested.fence
        &&& bound.sandbox@ == requested.sandbox@
        &&& bound.generation == requested.generation
    }
}

pub open spec fn provider_tool_input_rule<T>(value: Option<T>, result: Result<T, ()>) -> bool {
    match result {
        Ok(selected) => value == Some(selected),
        Err(()) => value is None,
    }
}

}
