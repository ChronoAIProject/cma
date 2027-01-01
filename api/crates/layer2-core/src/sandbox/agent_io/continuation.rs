//! Server-created, parent-bound input provenance. Source adapters own the opaque
//! proof schema and revalidate it; ordinary client messages cannot provide it.
use super::*;
use crate::ids::AgentResponseId;
use cma_sandbox_domain::command_parent::{
    continuation_parent_matches, ContinuationChild, ExpectedCommandParent, RetainedCommandParent,
};

pub use cma_conversation_types::sandbox::agent_io::ExternalEventContinuation;

pub trait ExternalEventContinuationPolicy {
    fn validate(&self) -> Result<(), CommandLedgerError>;
    fn require_parent(
        &self,
        envelope: &AgentCommandEnvelope,
        receipt: &AdmissionReceipt,
    ) -> Result<(), CommandLedgerError>;
}

impl ExternalEventContinuationPolicy for ExternalEventContinuation {
    fn validate(&self) -> Result<(), CommandLedgerError> {
        if self.parent_command_id.as_str().is_empty()
            || self.parent_response_id.as_str().is_empty()
            || self.parent_fingerprint.len() != 64
            || !self
                .parent_fingerprint
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || self.binding_generation == 0
            || self.source_generation == Some(0)
            || self.source_expires_at <= 0
            || self.artifact_id.is_empty()
            || self.artifact_id.len() > 128
            || self.artifact_id.chars().any(char::is_control)
            || !self.source_proof.is_object()
            || serde_json::to_vec(&self.source_proof).map_or(true, |v| v.len() > 16_384)
        {
            return Err(CommandLedgerError::Invalid);
        }
        Ok(())
    }
    fn require_parent(
        &self,
        envelope: &AgentCommandEnvelope,
        receipt: &AdmissionReceipt,
    ) -> Result<(), CommandLedgerError> {
        self.validate()?;
        let parent = &receipt.envelope;
        parent
            .validate_integrity()
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let expected = ExpectedCommandParent {
            command_id: self.parent_command_id.as_str(),
            response_id: self.parent_response_id.as_str(),
            fingerprint: &self.parent_fingerprint,
            binding_generation: self.binding_generation,
        };
        let retained = RetainedCommandParent {
            command_id: parent.command_id.as_str(),
            response_id: receipt.response_id.as_ref().map(AgentResponseId::as_str),
            fingerprint: &parent.request_fingerprint,
            grant_revision: parent.authorization.grant_revision,
            authority_id: parent.authorization.authority_id.as_bytes(),
            direct_event: parent.continuation.is_none()
                && parent.command.external_event().is_some(),
            agent_id: parent.agent_id.as_str(),
        };
        let child = ContinuationChild {
            agent_id: envelope.agent_id.as_str(),
            same_authorization: envelope.authorization == parent.authorization,
            same_owner: envelope.owner == parent.owner,
            same_actor: envelope.actor == parent.actor,
            api_source: envelope.source.kind == AgentSourceKind::Api,
            plain_append: matches!(&envelope.command, AgentCommand::Message { input, order: AgentInputOrder::Append, metadata }
                if input.external_event().is_none() && metadata.is_empty()),
        };
        if !continuation_parent_matches(expected, retained, child) {
            return Err(CommandLedgerError::Invalid);
        }
        Ok(())
    }
}

/// Live, nonserialized source authority, composed by the application adapter.
/// The ordered runtime writer invokes it again immediately before input IO.
#[async_trait::async_trait]
pub trait CommandSourceGuard: Send + Sync {
    async fn check(&self, envelope: &AgentCommandEnvelope)
        -> Result<(), CommandAuthorizationError>;
}
