use crate::sandbox::agent_io::AgentCommandPolicy as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ids::{AgentCommandId, AgentResponseId};
use crate::AgentId;

use super::super::{AdmittedAgentCommand, AgentCommand, CommandLedgerError, CommandStatusView};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetedResponse {
    pub response_id: AgentResponseId,
    pub turn_sequence: u64,
}

impl TargetedResponse {
    pub(super) fn validate(&self) -> Result<(), CommandLedgerError> {
        let id = self.response_id.as_str();
        if id.trim().is_empty()
            || id.len() > 256
            || id.chars().any(char::is_control)
            || !(1..=i64::MAX as u64).contains(&self.turn_sequence)
        {
            return Err(CommandLedgerError::Invalid);
        }
        Ok(())
    }

    pub fn fingerprint(
        &self,
        agent_id: &AgentId,
        expected_agent_revision: u64,
        command: &AgentCommand,
    ) -> Result<String, CommandLedgerError> {
        self.validate()?;
        if agent_id.as_str().is_empty()
            || !(1..=i64::MAX as u64).contains(&expected_agent_revision)
            || matches!(command, AgentCommand::Message { .. })
        {
            return Err(CommandLedgerError::Invalid);
        }
        let command = command
            .canonical()
            .map_err(|_| CommandLedgerError::Invalid)?;
        let value = serde_json::json!({
            "agent_id": agent_id,
            "response_id": self.response_id,
            "turn_sequence": self.turn_sequence,
            "expected_agent_revision": expected_agent_revision,
            "command": command,
        });
        let mut bytes = b"cma.agent-control.v2\n".to_vec();
        super::super::command::write_canonical(&value, &mut bytes)
            .map_err(|_| CommandLedgerError::Invalid)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

/// Internal service intent. Actor, source and custody are trusted parameters.
#[derive(Debug, Clone)]
pub struct TargetedControlSubmission {
    pub agent_id: AgentId,
    pub target: TargetedResponse,
    pub expected_agent_revision: u64,
    pub command: AgentCommand,
    pub idempotency_key: String,
}

/// Immutable top-level sidecar, outside the strict persisted v1 record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetedControlBinding {
    pub schema_version: u16,
    pub command_id: AgentCommandId,
    pub request_fingerprint: String,
    pub response_id: AgentResponseId,
    pub response_command_id: AgentCommandId,
    pub turn_sequence: u64,
    pub expected_agent_revision: u64,
    pub agent_created_at: String,
}

impl TargetedControlBinding {
    pub fn target(&self) -> TargetedResponse {
        TargetedResponse {
            response_id: self.response_id.clone(),
            turn_sequence: self.turn_sequence,
        }
    }

    pub fn validate(&self, record: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
        record.validate()?;
        let envelope = &record.receipt.envelope;
        let fingerprint = self
            .target()
            .fingerprint(
                &envelope.agent_id,
                self.expected_agent_revision,
                &envelope.command,
            )
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if self.schema_version != 1
            || self.command_id != envelope.command_id
            || self.response_command_id.as_str().is_empty()
            || self.response_command_id == self.command_id
            || self.request_fingerprint != fingerprint
            || record.receipt.response_id.is_some()
            || record.target_turn != Some(self.turn_sequence)
            || record
                .work
                .dispatch
                .as_ref()
                .is_some_and(|dispatch| dispatch.turn_sequence != self.turn_sequence)
            || crate::seconds_from_rfc3339(&self.agent_created_at).is_none()
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(())
    }

    /// Bind a claimed control to the original message before settling its turn.
    /// Admission and replay still validate the original record and fingerprint first.
    // formal: blocked — Borrow the two Layer 2 envelopes after ordered record validation and apply the complete Runner identity rule. | store::sandbox_mongo_integration_tests::transaction_reconciliation_tests::admission_leaf_fence::claimed_control_requires_the_original_message_and_owner
    pub fn validate_claimed_response(
        &self,
        record: &AdmittedAgentCommand,
        response: &AdmittedAgentCommand,
    ) -> Result<(), CommandLedgerError> {
        use crate::sandbox::agent_io::AgentOwner;
        use cma_operation_runner::fenced_timeout::turn_rules::{
            turn_binding_matches, ControlBinding, ControlRecord, SourceRecord, TurnOwner,
        };

        // formal: no decision — Preserve the owner kind and borrow its subject.
        fn owner(value: &AgentOwner) -> TurnOwner<'_> {
            match value {
                AgentOwner::Person { subject } => TurnOwner::Person(subject.as_str()),
                AgentOwner::Organization { subject } => TurnOwner::Organization(subject.as_str()),
            }
        }

        self.validate(record)?;
        response.validate()?;
        let control_envelope = &record.receipt.envelope;
        let source_envelope = &response.receipt.envelope;
        let binding = ControlBinding {
            command: self.command_id.as_str(),
            response_command: self.response_command_id.as_str(),
            response: self.response_id.as_str(),
            turn: self.turn_sequence,
        };
        let control = ControlRecord {
            command: control_envelope.command_id.as_str(),
            agent: control_envelope.agent_id.as_str(),
            owner: owner(&control_envelope.owner),
            response: record.receipt.response_id.as_ref().map(|id| id.as_str()),
            target: record.target_turn,
            dispatched_turn: record.work.dispatch.as_ref().map(|dispatch| dispatch.turn_sequence),
        };
        let source = SourceRecord {
            command: source_envelope.command_id.as_str(),
            agent: source_envelope.agent_id.as_str(),
            owner: owner(&source_envelope.owner),
            response: response.receipt.response_id.as_ref().map(|id| id.as_str()),
            message: matches!(source_envelope.command, AgentCommand::Message { .. }),
            dispatched_turn: response.work.dispatch.as_ref().map(|dispatch| dispatch.turn_sequence),
        };
        if turn_binding_matches(binding, control, source) {
            Ok(())
        } else {
            Err(CommandLedgerError::Corrupt)
        }
    }

    /// Historical provenance remains verifiable after the target has finished.
    pub fn validate_response(
        &self,
        record: &AdmittedAgentCommand,
        response: &AdmittedAgentCommand,
    ) -> Result<(), CommandLedgerError> {
        self.validate(record)?;
        response.validate()?;
        if response.receipt.envelope.command_id != self.response_command_id
            || response.receipt.response_id.as_ref() != Some(&self.response_id)
            || response.receipt.envelope.agent_id != record.receipt.envelope.agent_id
            || response.receipt.envelope.owner != record.receipt.envelope.owner
            || !matches!(
                response.receipt.envelope.command,
                AgentCommand::Message { .. }
            )
            || response
                .work
                .dispatch
                .as_ref()
                .is_none_or(|dispatch| dispatch.turn_sequence != self.turn_sequence)
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedTargetedControl {
    pub record: AdmittedAgentCommand,
    pub binding: TargetedControlBinding,
}

/// Scoped inspection under fresh authority. A refusal is returned only after
/// the store commits a fence proving this exact stale intent cannot be admitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetedControlInspection {
    Existing(Box<AdmittedTargetedControl>),
    Missing,
    /// The exact Cancel key is absent and only same-turn output has advanced
    /// since the submitted revision. Admission must prove that again.
    MissingAfterOutputAdvance,
    NotAdmitted,
}

/// Safe acceptance and delivery view. A Completed control means delivered;
/// the target response's own durable outcome establishes cancellation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetedControlStatusView {
    pub control: CommandStatusView,
    pub target: TargetedResponse,
    pub expected_agent_revision: u64,
}

impl TargetedControlStatusView {
    pub(super) fn from_record(value: &AdmittedTargetedControl) -> Self {
        Self {
            control: CommandStatusView::from_record(&value.record),
            target: value.binding.target(),
            expected_agent_revision: value.binding.expected_agent_revision,
        }
    }
}
