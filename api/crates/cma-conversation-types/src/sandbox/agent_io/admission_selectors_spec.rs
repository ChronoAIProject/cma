verus! {

pub open spec fn interactive_followup_rule<P, C, M>(
    continuation: &Option<P>, source: AgentSourceKind, command: &AgentCommand<C, M>, result: bool,
) -> bool {
    match (*command, source, *continuation) {
        (AgentCommand::Message { order, .. }, AgentSourceKind::UserInterface | AgentSourceKind::Api, None) =>
            result == (order is Append || order is InterruptAfterTurn),
        _ => !result,
    }
}

pub open spec fn ordinary_append_rule<P, C, M>(
    continuation: &Option<P>, source: AgentSourceKind, command: &AgentCommand<C, M>, result: bool,
) -> bool {
    let append = *command matches AgentCommand::Message { order: AgentInputOrder::Append, .. };
    result == (interactive_followup_rule(continuation, source, command, true) && append)
}

}
