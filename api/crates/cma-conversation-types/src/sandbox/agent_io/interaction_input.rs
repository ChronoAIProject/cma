#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interaction_input_spec.rs");

use serde::{Deserialize, Serialize};

use super::input::AgentContent;
use super::ExternalEventContext;
use crate::sandbox::task_acceptance::TaskAcceptanceIntent;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(rename = "AgentInput", deny_unknown_fields)
)]
pub struct AgentInput<Context = ExternalEventContext> {
    pub content: Vec<AgentContent<Context>>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub task_acceptance: Option<TaskAcceptanceIntent>,
}

impl AgentInput<ExternalEventContext> {
    // formal: core — Construct exactly one text item from the converted string without task intent. | Into<String> | Pass the converted text unchanged to the verified constructor. | sandbox::agent_io::interaction_input::input_from_text
    pub fn text(text: impl Into<String>) -> Self {
        input_from_text(text.into())
    }

    // formal: core — Borrow the first retained event context. | serde_json::Value | Forward the entire input to the checked selection on its concrete context type. | sandbox::agent_io::interaction_input::first_input_event
    pub fn external_event(&self) -> Option<&ExternalEventContext> {
        first_input_event(self)
    }
}

// Rule — Construct a single text item containing the original string and no task acceptance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures input_text_rule(&text, &result)))]
pub fn input_from_text<Context>(text: String) -> AgentInput<Context> {
    let mut content = Vec::new();
    content.push(AgentContent::Text { text });
    AgentInput {
        content,
        task_acceptance: None,
    }
}

// Rule — Borrow the external-event context of the earliest event item, or return absence if no event exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures earliest_input_event(input, result)))]
pub fn first_input_event<Context>(input: &AgentInput<Context>) -> Option<&Context> {
    let index = first_input_event_index(input)?;
    match &input.content[index] {
        AgentContent::ExternalEvent { context } => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(event_at(input, index as int, *context));
                assert(any_earliest_event(input, *context));
            }
            Some(context)
        }
        _ => None,
    }
}

// Rule — Lend the earliest event in place and preserve the task intent and every other item.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_input_event_mut_rule(old(input), final(input), result)))]
pub fn first_input_event_mut<Context>(input: &mut AgentInput<Context>) -> Option<&mut Context> {
    let index = first_input_event_index(input)?;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(first_event_slot(input) == index as int) by {
            let chosen = first_event_slot(input);
            assert(earliest_event_index(input, index as int));
            assert(earliest_event_index(input, chosen));
            if chosen < index as int {
                assert(!is_event(input.content@[chosen]));
            }
            if chosen > index as int {
                assert(!is_event(input.content@[index as int]));
            }
        }
    }
    match &mut input.content[index] {
        AgentContent::ExternalEvent { context } => Some(context),
        _ => None,
    }
}

// Rule — Locate the earliest event slot, or return absence if the ordered input contains none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_index_rule(input, result)))]
pub fn first_input_event_index<Context>(input: &AgentInput<Context>) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= input.content.len(),
            forall|i: int| 0 <= i < index ==> !is_event(input.content@[i]),
        decreases input.content.len() - index,
    ))]
    while index < input.content.len() {
        if matches!(input.content[index], AgentContent::ExternalEvent { .. }) {
            return Some(index);
        }
        index += 1;
    }
    None
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl<Context: serde::Serialize> serde::Serialize for AgentInput<Context> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, Context: serde::Deserialize<'de>> serde::Deserialize<'de> for AgentInput<Context> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
