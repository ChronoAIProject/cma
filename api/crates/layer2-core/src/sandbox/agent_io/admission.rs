//! Attribution and receipts for the separate command ledger. These are server
//! records, never accepted in place of authenticated command authorization.

use crate::sandbox::agent_io::AgentCommandPolicy as _;
use serde::{Deserialize, Serialize};

use crate::ids::{AgentCommandId, AgentResponseId};
use crate::sandbox::AgentOperationError;
use crate::AgentId;

use super::{AgentCommand, AGENT_IO_SCHEMA_VERSION};

pub use crate::resource_access::{ResourceActor as AgentActor, ResourceOwner as AgentOwner};

pub use cma_conversation_types::sandbox::agent_io::{
    AgentAuthorizationRevision, AgentCommandSource, AgentResponseStatus, AgentSourceKind,
    GUILD_LAUNCH_AUTHORITY_PREFIX, STARTUP_COMMAND_AUTHORITY_PREFIX,
};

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

    /// Integrity checking is not authorization. Only the authorization service
    /// may select these identity fields before the ledger writes this record.
    pub fn validate_integrity(&self) -> Result<(), AgentOperationError> {
        if self.continuation.as_ref().is_some_and(|proof| proof.validate().is_err()
            || self.authorization.grant_revision != Some(proof.binding_generation)
            || !self.authorization.authority_id.starts_with("binding:")
            || !matches!(&self.command, AgentCommand::Message { input, order: super::AgentInputOrder::Append, metadata }
                if input.external_event().is_none() && metadata.is_empty())) {
            return Err(AgentOperationError::Corrupt("input continuation provenance is invalid".into()));
        }
        if self.schema_version != AGENT_IO_SCHEMA_VERSION
            || self.command_id.as_str().is_empty()
            || self.agent_id.as_str().is_empty()
            || self.correlation_id.trim().is_empty()
            || self.correlation_id.len() > 256
            || self.authorization.authority_id.trim().is_empty()
            || self.authorization.policy_revision == 0
            || self.authorization.grant_revision == Some(0)
            || !self.authorization.valid_replay_principal()
            || self.request_fingerprint != self.command.fingerprint()?
        {
            return Err(AgentOperationError::Corrupt(
                "command envelope integrity is invalid".into(),
            ));
        }
        Ok(())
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

impl AdmissionReceipt {
    pub fn validate_integrity(&self) -> Result<(), AgentOperationError> {
        self.envelope.validate_integrity()?;
        if self.agent_order == 0
            || crate::seconds_from_rfc3339(&self.admitted_at).is_none()
            || (matches!(self.envelope.command, AgentCommand::Message { .. })
                && self.response_id.is_none())
            || self
                .response_id
                .as_ref()
                .is_some_and(|id| id.as_str().is_empty())
        {
            return Err(AgentOperationError::Corrupt(
                "admission receipt integrity is invalid".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "replay_principal_tests.rs"]
mod replay_principal_tests;
