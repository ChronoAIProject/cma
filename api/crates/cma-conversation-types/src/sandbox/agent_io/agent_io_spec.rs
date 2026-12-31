use vstd::prelude::*;

/// Production helpers used by the separate Verus consumer.
pub mod checked {
    pub use super::admission::{
        operation_scope_fields, operation_scope_inputs, replay_principal_allowed,
        replay_principal_bytes_allowed, replay_principal_length, replay_principal_text,
        scope_input, ScopeInput,
    };
    pub use super::admission_metadata::{response_metadata_plan, ResponseMetadata};
    pub use super::admission_selectors::{interactive_followup, ordinary_append};
    pub use super::command_authority::{
        authority_prefix, guild_authority_suffix, startup_authority_present,
        startup_operation_suffix,
    };
    pub use super::event_result;
    pub use super::external_event::{
        event_fields_valid, event_text, external_event_bytes_allowed, external_event_key_fields,
        external_event_key_inputs, external_event_length, external_event_text_allowed,
        render_runtime_reference, runtime_reference_text, validate_event_fields, EventText,
        ExternalEventField,
    };
    pub use super::input::AgentContent as AgentContentValue;
    pub use super::interaction_command::{
        command_external_event, command_external_event_mut, command_kind, command_message,
        command_task_acceptance, AgentCommand as AgentCommandValue,
    };
    pub use super::interaction_continuation::continuation_key_input;
    pub use super::interaction_event::envelope_event_key_inputs;
    pub use super::interaction_input::{
        first_input_event, first_input_event_index, first_input_event_mut, input_from_text,
        AgentInput as AgentInputValue,
    };
}

verus! {

use self::external_event::{event_fields_valid, EventText};

// The payload is inspected only after every text field passes. Serialization
// follows successful object inspection. Each callback has one result.
#[verifier::prophetic]
pub open spec fn payload_checks_ready<Object, Encode>(
    text: &EventText<'_>,
    object: Object,
    encode: Encode,
) -> bool
where
    Object: FnOnce() -> bool,
    Encode: FnOnce() -> Option<usize>,
{
    let fields_ok = event_fields_valid(text);
    &&& fields_ok ==> object.requires(())
    &&& fields_ok ==> !(object.ensures((), true) && object.ensures((), false))
    &&& fields_ok && object.ensures((), true) ==> encode.requires(())
    &&& fields_ok && object.ensures((), true) ==> forall|first: Option<usize>, second: Option<usize>|
        #![trigger encode.ensures((), first), encode.ensures((), second)]
        encode.ensures((), first) && encode.ensures((), second) ==> first == second
}

#[verifier::prophetic]
pub open spec fn event_result<Object, Encode>(
    text: &EventText<'_>,
    object: Object,
    encode: Encode,
    result: Result<(), ()>,
) -> bool
where
    Object: FnOnce() -> bool,
    Encode: FnOnce() -> Option<usize>,
{
    let accepted = event_fields_valid(text) && object.ensures((), true) && (
        exists|bytes: usize| #[trigger] encode.ensures((), Some(bytes)) && bytes <= 1_048_576
    );
    (result is Ok) == accepted
}

}
