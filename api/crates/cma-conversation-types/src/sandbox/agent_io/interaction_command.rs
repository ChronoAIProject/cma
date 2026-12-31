use std::collections::BTreeMap;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interaction_command_spec.rs");

use serde::{Deserialize, Serialize};

use super::interaction_input::{first_input_event, input_from_text};
use super::{AgentInput, AgentInputOrder, ExternalEventContext};
use crate::sandbox::task_acceptance::TaskAcceptanceIntent;
use crate::sandbox::{AgentApprovalDecision, AgentOperationKind};

/// Client-supplied intent only. No authority fields can be deserialized here.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum AgentCommand<Context = ExternalEventContext, Metadata = BTreeMap<String, String>> {
    Message {
        input: AgentInput<Context>,
        #[cfg_attr(not(verus_keep_ghost), serde(default))]
        order: AgentInputOrder,
        #[cfg_attr(not(verus_keep_ghost), serde(default))]
        metadata: Metadata,
    },
    Steer {
        input: AgentInput<Context>,
    },
    Interrupt,
    AnswerApproval {
        approval_id: String,
        decision: AgentApprovalDecision,
    },
}

impl AgentCommand {
    // formal: core — Create a message with exact text, Append order and empty metadata. | Into<String> and BTreeMap | Supply the converted original string and a new empty map to the checked constructor. | sandbox::agent_io::interaction_command::command_message
    pub fn message(text: impl Into<String>) -> Self {
        command_message(text.into(), BTreeMap::new())
    }

    // formal: core — Return the operation of the original command. | serde_json::Value and BTreeMap | Forward the entire concrete command without a projected tag. | sandbox::agent_io::interaction_command::command_kind
    pub const fn kind(&self) -> AgentOperationKind {
        command_kind(self)
    }

    // formal: core — Borrow the original task intent only for a Message. | serde_json::Value and BTreeMap | Forward the entire concrete command to the checked selector. | sandbox::agent_io::interaction_command::command_task_acceptance
    pub fn task_acceptance(&self) -> Option<&TaskAcceptanceIntent> {
        command_task_acceptance(self)
    }

    // formal: core — Borrow the first external event of the original Message or Steer input. | serde_json::Value and BTreeMap | Forward the entire concrete command to the checked selector. | sandbox::agent_io::interaction_command::command_external_event
    pub fn external_event(&self) -> Option<&ExternalEventContext> {
        command_external_event(self)
    }

    // formal: core — Lend the first retained event of the original Message or Steer input. | serde_json::Value and BTreeMap | Forward the original concrete command as an exclusive borrow. | sandbox::agent_io::interaction_command::command_external_event_mut
    pub fn external_event_mut(&mut self) -> Option<&mut ExternalEventContext> {
        command_external_event_mut(self)
    }
}

// Rule — Construct a Message with one original text item, absent task acceptance, Append order and the exact supplied metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_message_rule(&text, &metadata, &result)))]
pub fn command_message<Context, Metadata>(
    text: String,
    metadata: Metadata,
) -> AgentCommand<Context, Metadata> {
    AgentCommand::Message {
        input: input_from_text(text),
        order: AgentInputOrder::Append,
        metadata,
    }
}

// Rule — The operation matches the exact original command variant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_kind_rule(command, result)))]
pub const fn command_kind<Context, Metadata>(
    command: &AgentCommand<Context, Metadata>,
) -> AgentOperationKind {
    match command {
        AgentCommand::Message { .. } => AgentOperationKind::SendMessage,
        AgentCommand::Steer { .. } => AgentOperationKind::Steer,
        AgentCommand::Interrupt => AgentOperationKind::Interrupt,
        AgentCommand::AnswerApproval { .. } => AgentOperationKind::AnswerApproval,
    }
}

// Rule — Return the original Message task intent, and return absence for every other command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_task_rule(command, result)))]
pub fn command_task_acceptance<Context, Metadata>(
    command: &AgentCommand<Context, Metadata>,
) -> Option<&TaskAcceptanceIntent> {
    match command {
        AgentCommand::Message { input, .. } => input.task_acceptance.as_ref(),
        _ => None,
    }
}

// Rule — Return the earliest retained event of the actual Message or Steer input, or absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_event_rule(command, result)))]
pub fn command_external_event<Context, Metadata>(
    command: &AgentCommand<Context, Metadata>,
) -> Option<&Context> {
    match command {
        AgentCommand::Message { input, .. } | AgentCommand::Steer { input } => {
            first_input_event(input)
        }
        _ => None,
    }
}

// Rule — Lend the first retained event, with all other command fields and content slots preserved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_event_mut_rule(old(command), final(command), result)))]
pub fn command_external_event_mut<Context, Metadata>(
    command: &mut AgentCommand<Context, Metadata>,
) -> Option<&mut Context> {
    match command {
        AgentCommand::Message { input, .. } => {
            super::interaction_input::first_input_event_mut(input)
        }
        AgentCommand::Steer { input } => super::interaction_input::first_input_event_mut(input),
        _ => None,
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl<Context: serde::Serialize, Metadata: serde::Serialize> serde::Serialize for AgentCommand<Context, Metadata> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, Context: serde::Deserialize<'de>, Metadata: serde::Deserialize<'de>> serde::Deserialize<'de> for AgentCommand<Context, Metadata> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
