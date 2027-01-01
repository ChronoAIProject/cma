use cma_conversation_types::sandbox::agent_io::checked::{
    command_external_event, command_external_event_mut, command_kind, command_message,
    command_task_acceptance, first_input_event_index, first_input_event_mut, AgentCommandValue,
};
use cma_conversation_types::sandbox::AgentOperationKind;

verus! {

pub fn check_operation_wire_tag(kind: AgentOperationKind) {
    let tag = kind.wire_tag();
    let ghost correct = (kind is SendMessage ==> tag@ == "send_message"@)
        && (kind is Steer ==> tag@ == "steer"@)
        && (kind is Interrupt ==> tag@ == "interrupt"@)
        && (kind is AnswerApproval ==> tag@ == "answer_approval"@)
        && (kind is UpdateSettings ==> tag@ == "update_settings"@)
        && (kind is RefreshContext ==> tag@ == "refresh_context"@);
    assert(correct); // checks operation_wire_tag with check_operation_wire_tag in boundary::vocabulary::operation_labels_and_indices
}

pub fn check_command_message(text: String, metadata: u8) {
    let ghost original = text;
    let message = command_message::<u8, u8>(text, metadata);
    let ghost recorded = message;
    let ghost exact = recorded matches AgentCommandValue::Message { input, order, metadata: chosen }
        && order is Append && chosen == metadata
        && input.task_acceptance is None && input.content@.len() == 1
        && input.content@[0] == (AgentContentValue::Text { text: original });
    assert(exact); // checks command_message_rule with check_command_message in boundary::interaction::message_constructor_keeps_text_append_defaults_and_wire_shape
}

pub fn check_command_kind(command: &AgentCommandValue<u8, u8>) {
    let kind = command_kind(command);
    let ghost expected = match *command {
        AgentCommandValue::Steer { .. } => AgentOperationKind::Steer,
        AgentCommandValue::Interrupt => AgentOperationKind::Interrupt,
        AgentCommandValue::AnswerApproval { .. } => AgentOperationKind::AnswerApproval,
        _ => AgentOperationKind::SendMessage,
    };
    assert(kind == expected); // checks command_kind_rule with check_command_kind in boundary::interaction::all_command_kinds_follow_the_retained_variant
}

pub fn check_command_task(command: &AgentCommandValue<u8, u8>) {
    let task = command_task_acceptance(command);
    let ghost retained = *command;
    let ghost exact = match retained {
        AgentCommandValue::Message { input, .. } => match input.task_acceptance {
            Some(intent) => task matches Some(carried) && *carried == intent,
            None => task is None,
        },
        _ => task is None,
    };
    assert(exact); // checks command_task_rule with check_command_task in boundary::interaction::task_intent_is_message_only_and_keeps_the_declared_wire_form
}

pub fn check_command_event(command: &AgentCommandValue<u8, u8>) {
    let event = command_external_event(command);
    let ghost retained = *command;
    let ghost correct = match retained {
        AgentCommandValue::Message { input, .. } | AgentCommandValue::Steer { input } =>
            match event {
                None => forall|i: int| 0 <= i < input.content@.len() ==> !(#[trigger] input.content@[i] is ExternalEvent),
                Some(value) => exists|i: int| 0 <= i < input.content@.len()
                    && (#[trigger] input.content@[i]) == (AgentContentValue::ExternalEvent { context: *value })
                    && (forall|j: int| 0 <= j < i ==> !(#[trigger] input.content@[j] is ExternalEvent)),
            },
        _ => event is None,
    };
    assert(correct); // checks command_event_rule with check_command_event in boundary::interaction::command_event_borrow_touches_only_the_first_retained_slot
}

pub fn check_event_index(input: &AgentInputValue<u8>) {
    let index = first_input_event_index(input);
    let ghost correct = match index {
        None => forall|i: int| 0 <= i < input.content@.len() ==> !(#[trigger] input.content@[i] is ExternalEvent),
        Some(i) => i < input.content@.len() && input.content@[i as int] is ExternalEvent
            && (forall|j: int| 0 <= j < i ==> !(#[trigger] input.content@[j] is ExternalEvent)),
    };
    assert(correct); // checks event_index_rule with check_event_index in boundary::records::input_preserves_text_and_selects_earliest_event
}

pub fn check_input_event_mut(input: &mut AgentInputValue<u8>) {
    let ghost before = *input;
    let event = first_input_event_mut(input);
    let found = event.is_some();
    if let Some(value) = event {
        *value = 37;
    }
    let ghost exact = input.task_acceptance == before.task_acceptance && if found {
        exists|i: int| 0 <= i < before.content@.len()
            && (#[trigger] before.content@[i]) is ExternalEvent
            && (forall|j: int| 0 <= j < i ==> !(#[trigger] before.content@[j] is ExternalEvent))
            && input.content@ == before.content@.update(i, AgentContentValue::ExternalEvent { context: 37 })
    } else {
        input.content@ == before.content@
            && (forall|j: int| 0 <= j < before.content@.len() ==> !(#[trigger] before.content@[j] is ExternalEvent))
    };
    assert(exact); // checks first_input_event_mut_rule with check_input_event_mut in boundary::interaction::command_event_borrow_touches_only_the_first_retained_slot
}

pub fn check_command_event_mut(command: &mut AgentCommandValue<u8, u8>) {
    let ghost before = *command;
    let event = command_external_event_mut(command);
    let found = event.is_some();
    if let Some(value) = event {
        *value = 37;
    }
    let ghost finished = *command;
    let ghost exact = match before {
        AgentCommandValue::Message { input, order, metadata } =>
            finished matches AgentCommandValue::Message { input: updated, order: kept, metadata: carried }
            && kept == order && carried == metadata
            && updated.task_acceptance == input.task_acceptance
            && (found ==> exists|i: int| 0 <= i < input.content@.len()
                && (#[trigger] input.content@[i]) is ExternalEvent
                && (forall|j: int| 0 <= j < i ==> !(#[trigger] input.content@[j] is ExternalEvent))
                && updated.content@ == input.content@.update(i, AgentContentValue::ExternalEvent { context: 37 }))
            && (!found ==> updated.content@ == input.content@
                && (forall|j: int| 0 <= j < input.content@.len() ==> !(#[trigger] input.content@[j] is ExternalEvent))),
        AgentCommandValue::Steer { input } =>
            finished matches AgentCommandValue::Steer { input: updated }
            && updated.task_acceptance == input.task_acceptance
            && (found ==> exists|i: int| 0 <= i < input.content@.len()
                && (#[trigger] input.content@[i]) is ExternalEvent
                && (forall|j: int| 0 <= j < i ==> !(#[trigger] input.content@[j] is ExternalEvent))
                && updated.content@ == input.content@.update(i, AgentContentValue::ExternalEvent { context: 37 }))
            && (!found ==> updated.content@ == input.content@
                && (forall|j: int| 0 <= j < input.content@.len() ==> !(#[trigger] input.content@[j] is ExternalEvent))),
        _ => !found && *command == before,
    };
    assert(exact); // checks command_event_mut_rule with check_command_event_mut in boundary::interaction::command_event_borrow_touches_only_the_first_retained_slot
}

}
