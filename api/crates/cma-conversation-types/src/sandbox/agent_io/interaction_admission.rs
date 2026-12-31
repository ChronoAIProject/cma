//! Attribution and receipts for the separate command ledger. These are server
//! records, never accepted in place of authenticated command authorization.

use serde::{Deserialize, Serialize};

use cma_types::ids::{AgentCommandId, AgentResponseId};
use cma_types::AgentId;

use super::{
    AgentAuthorizationRevision, AgentCommand, AgentCommandSource, AgentSourceKind,
    GUILD_LAUNCH_AUTHORITY_PREFIX, STARTUP_COMMAND_AUTHORITY_PREFIX,
};
pub use cma_types::resource_access::{ResourceActor as AgentActor, ResourceOwner as AgentOwner};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCommandEnvelope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<super::ExternalEventContinuation>,
    pub schema_version: u16,
    pub command_id: AgentCommandId,
    pub agent_id: AgentId,
    pub owner: AgentOwner,
    pub actor: AgentActor,
    pub source: AgentCommandSource,
    pub correlation_id: String,
    pub request_fingerprint: String,
    pub authorization: AgentAuthorizationRevision,
    pub command: AgentCommand,
}

impl AgentCommandEnvelope {
    /// The actor of such a command is the owner, as for the owner's own
    /// input, so only this authority tells the two apart.
    pub fn has_guild_launch_authority(&self) -> bool {
        self.guild_launch_grant().is_some()
    }

    pub fn guild_launch_grant(&self) -> Option<&str> {
        self.authorization
            .authority_id
            .strip_prefix(GUILD_LAUNCH_AUTHORITY_PREFIX)
    }

    pub fn has_startup_command_authority(&self) -> bool {
        self.authorization
            .authority_id
            .starts_with(STARTUP_COMMAND_AUTHORITY_PREFIX)
    }

    pub fn startup_command_operation(&self) -> Option<&str> {
        self.authorization
            .authority_id
            .strip_prefix(STARTUP_COMMAND_AUTHORITY_PREFIX)
            .filter(|operation| {
                operation.len() == 64
                    && operation
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
    }

    pub fn is_first_message(&self) -> bool {
        matches!(self.actor, AgentActor::Trigger { .. })
            || matches!(
                self.source.kind,
                AgentSourceKind::Trigger | AgentSourceKind::Onboarding
            )
    }

    pub fn is_ordinary_append(&self) -> bool {
        self.is_interactive_followup()
            && matches!(
                self.command,
                AgentCommand::Message {
                    order: super::AgentInputOrder::Append,
                    ..
                }
            )
    }

    pub fn is_interactive_followup(&self) -> bool {
        self.continuation.is_none()
            && matches!(
                self.source.kind,
                AgentSourceKind::UserInterface | AgentSourceKind::Api
            )
            && matches!(
                self.command,
                AgentCommand::Message {
                    order: super::AgentInputOrder::Append
                        | super::AgentInputOrder::InterruptAfterTurn { .. },
                    ..
                }
            )
    }
}

/// Immutable acceptance facts. Delivery confirmation is separate from turn
/// completion, and a live stream is not evidence that this receipt was stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdmissionReceipt {
    pub envelope: AgentCommandEnvelope,
    pub response_id: Option<AgentResponseId>,
    pub admitted_at: String,
    pub agent_order: u64,
    pub event_cursor: u64,
}

impl AgentCommandEnvelope {
    /// Server provenance takes precedence over user-supplied message metadata.
    pub fn response_metadata(&self) -> std::collections::BTreeMap<String, String> {
        if let Some(proof) = &self.continuation {
            return [
                ("cma_parent_command_id", proof.parent_command_id.to_string()),
                (
                    "cma_parent_response_id",
                    proof.parent_response_id.to_string(),
                ),
                ("cma_parent_fingerprint", proof.parent_fingerprint.clone()),
                ("cma_artifact_id", proof.artifact_id.clone()),
                ("cma_command_fingerprint", self.request_fingerprint.clone()),
            ]
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect();
        }
        match &self.command {
            AgentCommand::Message { metadata, .. } => metadata.clone(),
            _ => Default::default(),
        }
    }
}
