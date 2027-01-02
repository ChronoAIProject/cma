//! Integrity checks for the retained command ledger and receipts.

use cma_operation_runner::fenced_timeout::turn_rules::{turn_retained_record, RetainedMessage, RetainedRecord};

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
    // formal: open — Validate retained provenance before the header and canonical fingerprint. | cma_operation_runner::fenced_timeout::turn_rules::turn_retained_record
    fn validate_integrity(&self) -> Result<(), AgentOperationError> {
        if let Some(proof) = &self.continuation {
            let valid = proof.validate().is_ok();
            let command = match &self.command {
                AgentCommand::Message { input, order, metadata } => Some(RetainedMessage {
                    append: *order == super::AgentInputOrder::Append,
                    external_event: input.external_event().is_some(),
                    has_metadata: !metadata.is_empty(),
                }),
                _ => None,
            };
            let evidence = RetainedRecord::Continuation {
                valid,
                grant: self.authorization.grant_revision,
                binding_generation: proof.binding_generation,
                binding_authority: self.authorization.authority_id.starts_with("binding:"),
                command,
            };
            if !turn_retained_record(evidence) {
                return Err(AgentOperationError::Corrupt("input continuation provenance is invalid".into()));
            }
        }
        let header = RetainedRecord::Envelope {
            schema: self.schema_version,
            expected_schema: AGENT_IO_SCHEMA_VERSION,
            command: self.command_id.as_str(),
            agent: self.agent_id.as_str(),
            correlation_len: self.correlation_id.len(),
            correlation_has_text: !self.correlation_id.trim().is_empty(),
            authority_has_text: !self.authorization.authority_id.trim().is_empty(),
            policy: self.authorization.policy_revision,
            grant: self.authorization.grant_revision,
            replay_principal: self.authorization.valid_replay_principal(),
        };
        if !turn_retained_record(header) || !turn_retained_record(RetainedRecord::Fingerprint {
            stored: &self.request_fingerprint,
            canonical: &self.command.fingerprint()?,
        }) {
            return Err(AgentOperationError::Corrupt("command envelope integrity is invalid".into()));
        }
        Ok(())
    }
}

impl AdmissionIntegrity for AdmissionReceipt {
    // formal: open — Validate the envelope before checking exact receipt fields. | cma_operation_runner::fenced_timeout::turn_rules::turn_retained_record
    fn validate_integrity(&self) -> Result<(), AgentOperationError> {
        self.envelope.validate_integrity()?;
        let receipt = RetainedRecord::Receipt {
            order: self.agent_order,
            admission: crate::seconds_from_rfc3339(&self.admitted_at),
            message: matches!(self.envelope.command, AgentCommand::Message { .. }),
            response: self.response_id.as_ref().map(|id| id.as_str()),
        };
        if !turn_retained_record(receipt) {
            return Err(AgentOperationError::Corrupt("admission receipt integrity is invalid".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "replay_principal_tests.rs"]
mod replay_principal_tests;
