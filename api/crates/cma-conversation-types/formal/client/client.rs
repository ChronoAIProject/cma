use cma_conversation_types::sandbox::agent_io::{
    checked::{
        external_event_bytes_allowed, external_event_length, replay_principal_bytes_allowed,
        replay_principal_length, scope_input, ExternalEventField, ScopeInput,
    },
    is_first_message as first_message_origin, AgentInputOrder, AgentResponseStatus, AgentSourceKind,
};
use cma_conversation_types::sandbox::AgentApprovalDecision;
use cma_types::{resource_access::ResourceActor, SubjectId};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_approval_label(decision: AgentApprovalDecision) {
    let label = decision.as_str();
    let expected = match decision {
        AgentApprovalDecision::Allow => "allow",
        AgentApprovalDecision::Deny => "deny",
        AgentApprovalDecision::Abort => "abort",
    };
    assert(label@ == expected@); // checks approval_label with check_approval_label in boundary::vocabulary::approval_labels_and_const_strings
}

pub fn check_terminal_status(status: AgentResponseStatus) {
    let terminal = status.is_terminal();
    let running = match status {
        AgentResponseStatus::Queued | AgentResponseStatus::InProgress | AgentResponseStatus::WaitingAction => true,
        _ => false,
    };
    assert(terminal == !running); // checks terminal_status with check_terminal_status in boundary::vocabulary::response_labels_and_const_terminality
}

pub fn check_dispatch_fence(order: AgentInputOrder) {
    let result = order.dispatch_order();
    let expected = match order {
        AgentInputOrder::Append => AgentInputOrder::Append,
        AgentInputOrder::AfterTurn { turn_sequence } => AgentInputOrder::AfterTurn { turn_sequence },
        AgentInputOrder::AfterLatestTurn { turn_sequence } =>
            AgentInputOrder::AfterTurn { turn_sequence: Some(turn_sequence) },
        AgentInputOrder::InterruptAfterTurn { turn_sequence } =>
            AgentInputOrder::InterruptAfterTurn { turn_sequence },
    };
    assert(result == expected); // checks dispatch_fence with check_dispatch_fence in boundary::orders::dispatch_preserves_each_fence_except_latest
}

pub fn check_selected_scope(replay_principal: &Option<String>, legacy: &u64, principal: &u32) {
    let selected = scope_input(replay_principal, legacy, principal);
    let ghost selected_correctly = match selected {
        ScopeInput::Legacy(input) => replay_principal is None && *input == *legacy,
        ScopeInput::Principal(input) => replay_principal is Some && *input == *principal,
    };
    assert(selected_correctly); // checks selected_scope with check_selected_scope in boundary::scopes::scope_digest_serializes_only_the_selected_value
}

pub fn check_replay_principal_length(bytes: usize) {
    let allowed = replay_principal_bytes_allowed(bytes);
    assert(allowed == (bytes > 0 && bytes < 257)); // checks replay_principal_length with check_replay_principal_length in boundary::scopes::principal_accepts_absence_and_one_to_256_clean_utf8_bytes
}

proof fn replay_principal_length_boundaries() {
    assert(replay_principal_length(0, false));
    assert(!replay_principal_length(0, true));
    assert(replay_principal_length(1, true));
    assert(!replay_principal_length(1, false));
    assert(replay_principal_length(256, true));
    assert(!replay_principal_length(256, false));
    assert(replay_principal_length(257, false));
    assert(!replay_principal_length(257, true));
}

pub fn check_external_event_length(field: ExternalEventField, bytes: usize) {
    let ghost expected = match field {
        ExternalEventField::Identifier => bytes < 513,
        ExternalEventField::Reference => bytes < 4097,
        ExternalEventField::Payload => bytes < 1_048_577,
    };
    let allowed = external_event_bytes_allowed(field, bytes);
    assert(allowed == expected); // checks external_event_length with check_external_event_length in boundary::events::each_identifier_and_reference_has_its_own_byte_limit
}

proof fn external_event_length_boundaries() {
    assert(external_event_length(ExternalEventField::Identifier, 512, true));
    assert(!external_event_length(ExternalEventField::Identifier, 512, false));
    assert(external_event_length(ExternalEventField::Identifier, 513, false));
    assert(!external_event_length(ExternalEventField::Identifier, 513, true));
    assert(external_event_length(ExternalEventField::Reference, 4096, true));
    assert(!external_event_length(ExternalEventField::Reference, 4096, false));
    assert(external_event_length(ExternalEventField::Reference, 4097, false));
    assert(!external_event_length(ExternalEventField::Reference, 4097, true));
    assert(external_event_length(ExternalEventField::Payload, 1_048_576, true));
    assert(!external_event_length(ExternalEventField::Payload, 1_048_576, false));
    assert(external_event_length(ExternalEventField::Payload, 1_048_577, false));
    assert(!external_event_length(ExternalEventField::Payload, 1_048_577, true));
}

pub fn check_first_message_origin(actor: &ResourceActor, subject: SubjectId) {
    let observed = first_message_origin(actor, AgentSourceKind::UserInterface);
    assert(observed <==> actor is Trigger);
    let human = ResourceActor::Human { subject };
    let trigger = first_message_origin(&human, AgentSourceKind::Trigger);
    let onboarding = first_message_origin(&human, AgentSourceKind::Onboarding);
    assert(trigger && onboarding);
    let ordinary = first_message_origin(&human, AgentSourceKind::Api);
    assert(!ordinary);
}

}

include!("scope_inputs_client.rs");
include!("event_key_inputs_client.rs");
include!("replay_text_client.rs");
include!("event_validation_client.rs");

include!("command_authority_client.rs");

include!("first_message_client.rs");

include!("interaction_input_client.rs");

include!("interaction_command_client.rs");

include!("admission_records_client.rs");
