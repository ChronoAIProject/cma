//! Promote an ordinary queued input to the successor of an interrupted turn.
mod reservation;
mod service;

use cma_conversation_domain::lifecycle_report::turn_is_interruptible;
use cma_conversation_domain::queued_promotion::{
    input_is_promotable, valid_queued_promotion, QueuedPromotion,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    queued_input_editable_actor, AdmittedAgentCommand, AdmittedInterruptingMessage, AgentCommand,
    AgentInputOrder, AgentResponseStatus, CommandLedgerError, CommandWorkState,
    QueuedCancellationTarget, TargetedResponse,
};
use crate::ids::{AgentCommandId, AgentResponseId};
use crate::sandbox::{
    task_status::{agent_state, sandbox_state},
    Agent, SandboxStatus,
};
use crate::AgentId;

pub use reservation::QueuedInterruptReservation;

#[derive(Debug, Clone)]
pub struct QueuedInterruptSubmission {
    pub agent_id: AgentId,
    pub source: QueuedCancellationTarget,
    pub target: TargetedResponse,
    pub expected_agent_revision: u64,
    pub idempotency_key: String,
}

/// Additional provenance alongside the ordinary interruption's target binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueuedInterruptBinding {
    pub schema_version: u16,
    pub command_id: AgentCommandId,
    pub source: QueuedCancellationTarget,
    pub successor_command_id: AgentCommandId,
    pub successor_response_id: AgentResponseId,
    pub request_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedQueuedInterrupt {
    pub pair: AdmittedInterruptingMessage,
    pub binding: QueuedInterruptBinding,
    pub response: AdmittedAgentCommand,
}

pub(super) fn active_for_queued_interrupt(agent: &Agent, parent: SandboxStatus) -> bool {
    turn_is_interruptible(
        sandbox_state(parent),
        agent_state(agent.status),
        agent.requested_stop_reason.is_some(),
    )
}

fn fingerprint(
    source: &QueuedCancellationTarget,
    agent: &AgentId,
    control_fingerprint: &str,
    message_fingerprint: &str,
) -> Result<String, CommandLedgerError> {
    let mut digest = Sha256::new();
    digest.update(b"cma.queued-interrupt.v1\n");
    digest.update(source.fingerprint(agent)?);
    digest.update(control_fingerprint);
    digest.update(message_fingerprint);
    Ok(format!("{:x}", digest.finalize()))
}

pub(super) fn promotable_input(record: &AdmittedAgentCommand) -> bool {
    let envelope = &record.receipt.envelope;
    input_is_promotable(
        queued_input_editable_actor(record),
        envelope.is_ordinary_append(),
        envelope.has_startup_command_authority(),
        envelope.command.task_acceptance().is_some(),
    )
}

fn priority_message(
    record: &AdmittedAgentCommand,
    turn_sequence: u64,
) -> Result<AgentCommand, CommandLedgerError> {
    if !promotable_input(record) {
        return Err(CommandLedgerError::NotAdmissible);
    }
    let mut command = record.effective_command()?;
    let AgentCommand::Message { order, .. } = &mut command else {
        return Err(CommandLedgerError::Corrupt);
    };
    *order = AgentInputOrder::InterruptAfterTurn { turn_sequence };
    Ok(command)
}

impl QueuedInterruptBinding {
    pub fn validate(
        &self,
        pair: &AdmittedInterruptingMessage,
        response: &AdmittedAgentCommand,
    ) -> Result<(), CommandLedgerError> {
        let control = &pair.control;
        control.binding.validate(&control.record)?;
        pair.message.validate()?;
        response.validate()?;
        let cancel = &control.record.receipt.envelope;
        let sent = &pair.message.receipt.envelope;
        let queued = &response.receipt.envelope;
        let named = self.command_id == cancel.command_id
            && cancel.command == AgentCommand::Interrupt
            && self.successor_command_id == sent.command_id
            && pair.message.receipt.response_id.as_ref() == Some(&self.successor_response_id)
            && self.source.source_command_id == queued.command_id
            && response.receipt.response_id.as_ref() == Some(&self.source.response_id);
        let distinct = self.successor_response_id != self.source.response_id
            && self.successor_response_id != control.binding.response_id
            && self.source.source_command_id != control.binding.response_command_id
            && self.source.response_id != control.binding.response_id
            && queued.command_id != sent.command_id
            && [queued, sent]
                .iter()
                .all(|other| other.command_id != cancel.command_id);
        let same_actor = [queued, sent].iter().all(|other| {
            other.agent_id == cancel.agent_id
                && other.owner == cancel.owner
                && other.actor == cancel.actor
        });
        let promotion = QueuedPromotion {
            version: self.schema_version,
            named,
            distinct,
            same_actor,
            cancelled_unstarted: response.status == AgentResponseStatus::Cancelled
                && response.target_turn.is_none()
                && response.work == CommandWorkState::default(),
            expected: self.source.expected_command_revision,
            revision: response.revision,
            edited: response
                .queued_input
                .as_ref()
                .map(|edit| edit.command_revision),
        };
        if !valid_queued_promotion(promotion)
            || priority_message(response, control.binding.turn_sequence)
                .map_err(|_| CommandLedgerError::Corrupt)?
                != sent.command
            || self.request_fingerprint
                != fingerprint(
                    &self.source,
                    &sent.agent_id,
                    &control.binding.request_fingerprint,
                    &sent.request_fingerprint,
                )
                .map_err(|_| CommandLedgerError::Corrupt)?
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
