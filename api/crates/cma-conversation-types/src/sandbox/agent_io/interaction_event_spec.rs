use super::interaction_command::command_event_rule;

verus! {

pub open spec fn selected_key_context<V, M, P>(
    envelope: &AgentCommandEnvelope<ExternalEventContext<V>, M, P>,
    context: ExternalEventContext<V>,
    key: (&str, &str, &str),
) -> bool {
    &&& command_event_rule(&envelope.command, Some(&context))
    &&& key.0@ == envelope.authorization.authority_id@
    &&& key.1@ == context.conversation_id@
    &&& key.2@ == context.event_id@
}

pub open spec fn envelope_event_key_rule<V, M, P>(
    envelope: &AgentCommandEnvelope<ExternalEventContext<V>, M, P>,
    result: Option<(&str, &str, &str)>,
) -> bool {
    match result {
        None => command_event_rule(&envelope.command, None),
        Some(key) => any_key_context(envelope, key),
    }
}

pub open spec fn any_key_context<V, M, P>(
    envelope: &AgentCommandEnvelope<ExternalEventContext<V>, M, P>,
    key: (&str, &str, &str),
) -> bool {
    exists|context: ExternalEventContext<V>| #[trigger] selected_key_context(envelope, context, key)
}

}
