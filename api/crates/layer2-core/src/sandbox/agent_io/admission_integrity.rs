//! Integrity checks for the retained command ledger and receipts.

use crate::sandbox::AgentOperationError;

use super::{
    AgentCommand, AgentCommandPolicy, ExternalEventContinuationPolicy, AGENT_IO_SCHEMA_VERSION,
};

pub use cma_conversation_types::sandbox::agent_io::{
    AdmissionReceipt, AgentActor, AgentAuthorizationRevision, AgentCommandEnvelope,
    AgentCommandSource, AgentOwner, AgentResponseStatus, AgentSourceKind,
    GUILD_LAUNCH_AUTHORITY_PREFIX,
};

/// Validate retained admission facts before using them as evidence.
pub trait AdmissionIntegrity {
    fn validate_integrity(&self) -> Result<(), AgentOperationError>;
}

impl AdmissionIntegrity for AgentCommandEnvelope {
    /// Integrity checking is not authorization. Only the authorization service
    /// may select these identity fields before the ledger writes this record.
    fn validate_integrity(&self) -> Result<(), AgentOperationError> {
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

impl AdmissionIntegrity for AdmissionReceipt {
    fn validate_integrity(&self) -> Result<(), AgentOperationError> {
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
