use cma_conversation_types::sandbox::agent_io::{
    checked::{
        continuation_key_input, envelope_event_key_inputs, interactive_followup, ordinary_append,
        response_metadata_plan, ResponseMetadata,
    },
    AgentCommandEnvelope, ExternalEventContext,
    ExternalEventContinuation,
};

verus! {

pub fn check_interactive_followup(
    continuation: &Option<u8>, source: AgentSourceKind, command: &AgentCommandValue<u8, u8>,
) {
    let allowed = interactive_followup(continuation, source, command);
    let ghost retained = *command;
    let ghost order = match retained {
        AgentCommandValue::Message { order, .. } => order is Append || order is InterruptAfterTurn,
        _ => false,
    };
    let ghost expected = !(continuation is Some
        || source is Trigger || source is Onboarding || source is Channel || !order);
    assert(allowed == expected); // checks interactive_followup_rule with check_interactive_followup in boundary::admission::admission_selectors_pin_source_order_and_continuation
}

pub fn check_ordinary_append(
    continuation: &Option<u8>, source: AgentSourceKind, command: &AgentCommandValue<u8, u8>,
) {
    let allowed = ordinary_append(continuation, source, command);
    let ghost retained = *command;
    let ghost append = retained matches AgentCommandValue::Message { order: AgentInputOrder::Append, .. };
    let ghost expected = append && continuation is None && (source is UserInterface || source is Api);
    assert(allowed == expected); // checks ordinary_append_rule with check_ordinary_append in boundary::admission::admission_selectors_pin_source_order_and_continuation
}

pub fn check_response_metadata(envelope: &AgentCommandEnvelope<u8, u8, u8>) {
    let metadata = response_metadata_plan(envelope);
    let ghost original = *envelope;
    let ghost correct = match original.continuation {
        Some(continuation) => metadata matches ResponseMetadata::Continuation(fields)
            && fields@[0].0@ == "cma_parent_command_id"@
            && fields@[0].1@ == continuation.parent_command_id.0@
            && fields@[1].0@ == "cma_parent_response_id"@
            && fields@[1].1@ == continuation.parent_response_id.0@
            && fields@[2].0@ == "cma_parent_fingerprint"@
            && fields@[2].1@ == continuation.parent_fingerprint@
            && fields@[3].0@ == "cma_artifact_id"@
            && fields@[3].1@ == continuation.artifact_id@
            && fields@[4].0@ == "cma_command_fingerprint"@
            && fields@[4].1@ == original.request_fingerprint@,
        None => match original.command {
            AgentCommandValue::Message { metadata: original, .. } =>
                metadata matches ResponseMetadata::Message(carried) && *carried == original,
            _ => metadata is Empty,
        },
    };
    assert(correct); // checks response_metadata_rule with check_response_metadata in boundary::admission::response_metadata_uses_all_five_retained_provenance_fields
}

pub fn check_continuation_key_input(record: &ExternalEventContinuation<u8>) {
    let (command, artifact) = continuation_key_input(record);
    assert(command@ == record.parent_command_id.0@ && artifact@ == record.artifact_id@); // checks continuation_key_rule with check_continuation_key_input in boundary::admission::continuation_key_uses_the_original_parent_and_artifact
}

pub fn check_envelope_event_key_inputs(envelope: &AgentCommandEnvelope<ExternalEventContext<u8>, u8, u8>) {
    let projected = envelope_event_key_inputs(envelope);
    let ghost retained = envelope.command;
    let ghost correct = match retained {
        AgentCommandValue::Message { input, .. } | AgentCommandValue::Steer { input } =>
            match projected {
                None => forall|i: int| 0 <= i < input.content@.len() ==> !(#[trigger] input.content@[i] is ExternalEvent),
                Some((authority, conversation, event)) => authority@ == envelope.authorization.authority_id@
                    && (exists|i: int| 0 <= i < input.content@.len()
                        && ((#[trigger] input.content@[i]) matches AgentContentValue::ExternalEvent { context }
                            && context.conversation_id@ == conversation@
                            && context.event_id@ == event@)
                        && (forall|j: int| 0 <= j < i ==> !(#[trigger] input.content@[j] is ExternalEvent))),
            },
        _ => projected is None,
    };
    assert(correct); // checks envelope_event_key_rule with check_envelope_event_key_inputs in boundary::admission::event_key_uses_the_envelope_authority_and_first_event_coordinates
}

}
