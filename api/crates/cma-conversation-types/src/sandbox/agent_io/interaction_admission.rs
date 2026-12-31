//! Server-created descriptions and acceptance facts for the command ledger.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use cma_types::ids::{AgentCommandId, AgentResponseId};
use cma_types::AgentId;

use super::interaction_continuation::ExternalEventContinuation;
use super::{AgentAuthorizationRevision, AgentCommand, AgentCommandSource, ExternalEventContext};

pub use cma_types::resource_access::{ResourceActor as AgentActor, ResourceOwner as AgentOwner};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(
        deny_unknown_fields,
        bound(
            deserialize = "Context: Deserialize<'de>, Metadata: Deserialize<'de> + Default, Proof: Deserialize<'de>"
        )
    )
)]
pub struct AgentCommandEnvelope<
    Context = ExternalEventContext,
    Metadata = BTreeMap<String, String>,
    Proof = serde_json::Value,
> {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub continuation: Option<ExternalEventContinuation<Proof>>,
    pub schema_version: u16,
    pub command_id: AgentCommandId,
    pub agent_id: AgentId,
    pub owner: AgentOwner,
    pub actor: AgentActor,
    pub source: AgentCommandSource,
    pub correlation_id: String,
    pub request_fingerprint: String,
    pub authorization: AgentAuthorizationRevision,
    pub command: AgentCommand<Context, Metadata>,
}

/// Immutable acceptance facts. Delivery confirmation is separate from turn
/// completion, and a live stream is not evidence that this receipt was stored.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AdmissionReceipt {
    pub envelope: AgentCommandEnvelope,
    pub response_id: Option<AgentResponseId>,
    pub admitted_at: String,
    pub agent_order: u64,
    pub event_cursor: u64,
}

impl AgentCommandEnvelope {
    // formal: core — Identify the retained Guild launch authority. | UTF-8 bytes | Use the authorization of this envelope. | sandbox::agent_io::command_authority::guild_authority_suffix
    pub fn has_guild_launch_authority(&self) -> bool {
        self.authorization.has_guild_launch_authority()
    }

    // formal: core — Borrow the original Guild grant. | UTF-8 bytes | Use the authorization of this envelope. | sandbox::agent_io::command_authority::guild_authority_suffix
    pub fn guild_launch_grant(&self) -> Option<&str> {
        self.authorization.guild_launch_grant()
    }

    // formal: core — Identify the retained startup namespace. | UTF-8 bytes | Use the authorization of this envelope. | sandbox::agent_io::command_authority::startup_authority_present
    pub fn has_startup_command_authority(&self) -> bool {
        self.authorization.has_startup_command_authority()
    }

    // formal: core — Borrow the original startup operation. | UTF-8 bytes | Use the authorization of this envelope. | sandbox::agent_io::command_authority::startup_operation_suffix
    pub fn startup_command_operation(&self) -> Option<&str> {
        self.authorization.startup_command_operation()
    }

    // formal: core — Classify the first message from the retained actor and source. | serde_json::Value and BTreeMap | Pass both original fields to the checked selector. | sandbox::agent_io::first_message::is_first_message
    pub fn is_first_message(&self) -> bool {
        super::is_first_message(&self.actor, self.source.kind)
    }

    // formal: core — Select ordinary appends. | serde_json::Value and BTreeMap | Forward the original continuation, source and command. | sandbox::agent_io::admission_selectors::ordinary_append
    pub fn is_ordinary_append(&self) -> bool {
        super::admission_selectors::ordinary_append(
            &self.continuation,
            self.source.kind,
            &self.command,
        )
    }

    // formal: core — Select interactive follow-ups. | serde_json::Value and BTreeMap | Forward the original continuation, source and command. | sandbox::agent_io::admission_selectors::interactive_followup
    pub fn is_interactive_followup(&self) -> bool {
        super::admission_selectors::interactive_followup(
            &self.continuation,
            self.source.kind,
            &self.command,
        )
    }

    // formal: core — Give server provenance precedence over supplied metadata. | BTreeMap | Collect the proved pairs, clone the selected message map or return an empty map. | sandbox::agent_io::admission_metadata::response_metadata_plan
    pub fn response_metadata(&self) -> BTreeMap<String, String> {
        use super::admission_metadata::{response_metadata_plan, ResponseMetadata};

        match response_metadata_plan(self) {
            ResponseMetadata::Continuation(fields) => fields
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
            ResponseMetadata::Message(metadata) => metadata.clone(),
            ResponseMetadata::Empty => BTreeMap::new(),
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl<Context: serde::Serialize, Metadata: serde::Serialize, Proof: serde::Serialize> serde::Serialize for AgentCommandEnvelope<Context, Metadata, Proof> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, Context: serde::Deserialize<'de>, Metadata: serde::Deserialize<'de>, Proof: serde::Deserialize<'de>> serde::Deserialize<'de> for AgentCommandEnvelope<Context, Metadata, Proof> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for AdmissionReceipt { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for AdmissionReceipt { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
