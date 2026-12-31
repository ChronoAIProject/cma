verus! {

pub open spec fn operation_agent_identity_rule(requested: &str, observed: &str, result: bool) -> bool {
    result <==> requested@ == observed@
}

pub open spec fn operation_agent_stop_rule<R>(status: AgentStatus, stop_reason: Option<&R>, result: Result<(), AgentStatus>) -> bool {
    match result {
        Ok(()) => stop_reason is None,
        Err(original) => stop_reason is Some && original == status,
    }
}

pub open spec fn issued_interrupt_scope_rule(
    requested: &str, observed: &str, stopping: bool,
    selected_turn: Option<u64>, active_turn: Option<u64>, result: bool,
) -> bool {
    match active_turn {
        Some(turn) => result <==> requested@ == observed@ && !stopping && selected_turn == Some(turn),
        None => !result,
    }
}

pub open spec fn operation_caller_rule(expected: OperationCaller<'_>, current: OperationCaller<'_>, result: bool) -> bool {
    result <==> expected.subject@ == current.subject@ && expected.grants@.len() == current.grants@.len()
        && forall|i: int| 0 <= i < expected.grants@.len() ==> #[trigger] expected.grants@[i] == current.grants@[i]
}

pub open spec fn operation_authority_rule<S, C>(settings: Option<S>, command: Option<C>, result: OperationAuthority<S, C>) -> bool {
    match result {
        OperationAuthority::Settings(chosen) => settings == Some(chosen),
        OperationAuthority::Command(chosen) => settings is None && command == Some(chosen),
        OperationAuthority::Personal => settings is None && command is None,
    }
}

pub open spec fn authorized_operation_read_rule<R>(
    requested: &str,
    observed: &str,
    access: AgentReadAccess,
    status: AgentStatus,
    stop_reason: Option<&R>,
    result: Result<(), AgentReadRefusal>,
) -> bool {
    let visible = requested@ == observed@
        && (access is Scoped || access == AgentReadAccess::Personal { interact: true });
    match result {
        Ok(()) => visible && stop_reason is None,
        Err(AgentReadRefusal::NotFound) => !visible,
        Err(AgentReadRefusal::Stopped(original)) => visible && stop_reason is Some && original == status,
    }
}

}
