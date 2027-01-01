use super::super::{
    queued_cancellation::reservation::validate_source, AdmittedAgentCommand,
    AdmittedInterruptingMessage, CommandLane, CommandLedgerError, InterruptingMessageReservation,
    QueuedCancellationTarget,
};
use super::{
    active_for_queued_interrupt, fingerprint, priority_message, AdmittedQueuedInterrupt,
    QueuedInterruptBinding,
};
use crate::sandbox::agent_io::AgentCommandPolicy as _;
use crate::sandbox::Agent;
use sha2::{Digest, Sha256};

impl InterruptingMessageReservation {
    #[doc(hidden)]
    pub fn scope_queued_key(&mut self) {
        // Raw keys cannot contain a control character. An ordinary interruption
        // cannot choose a raw key equal to this operation's hash input.
        let mut digest = Sha256::new();
        digest.update(b"cma.queued-interrupt-key.v1\0");
        digest.update(self.control.command.key_sha256.as_bytes());
        self.control.command.key_sha256 = format!("{:x}", digest.finalize());
        self.message
            .key_sha256
            .clone_from(&self.control.command.key_sha256);
    }
}

#[derive(Debug, Clone)]
pub struct QueuedInterruptReservation {
    pub pair: InterruptingMessageReservation,
    pub source: QueuedCancellationTarget,
}

impl QueuedInterruptReservation {
    pub fn validate(&self) -> Result<(), CommandLedgerError> {
        self.pair.validate()?;
        let envelope = &self.pair.control.command.envelope;
        self.source.fingerprint(&envelope.agent_id)?;
        if self.source.response_id == self.pair.control.target.response_id
            || self.source.source_command_id == envelope.command_id
            || self.source.source_command_id == self.pair.message.envelope.command_id
            || self.pair.message.response_id.as_ref() == Some(&self.source.response_id)
        {
            return Err(CommandLedgerError::Invalid);
        }
        Ok(())
    }

    /// Mutate transaction-local copies only. The pair admission independently
    /// fences the current target, including any permitted output-only advance.
    pub fn consume(
        &self,
        agent: &Agent,
        response: &mut AdmittedAgentCommand,
        lane: &mut CommandLane,
    ) -> Result<(), CommandLedgerError> {
        let control = &self.pair.control;
        let envelope = &control.command.envelope;
        validate_source(agent, &envelope.owner, response, &self.source.response_id)?;
        if response.receipt.envelope.command_id != self.source.source_command_id
            || response.receipt.envelope.actor != envelope.actor
            || envelope.agent_id != agent.id
            || control.agent_created_at != agent.created_at
        {
            return Err(CommandLedgerError::NotFound);
        }
        if !active_for_queued_interrupt(agent, control.command.parent.status)
            || agent.conversation.active_turn != Some(control.target.turn_sequence)
        {
            return Err(CommandLedgerError::NotAdmissible);
        }
        if response.revision != self.source.expected_command_revision
            || response.queue_expired(&crate::now_rfc3339())
            || priority_message(response, control.target.turn_sequence)?
                != self.pair.message.envelope.command
        {
            return Err(CommandLedgerError::Conflict);
        }
        self.source.cancel(response, lane)
    }

    pub fn binding_for(&self) -> Result<QueuedInterruptBinding, CommandLedgerError> {
        let envelope = &self.pair.control.command.envelope;
        let successor = &self.pair.message;
        Ok(QueuedInterruptBinding {
            schema_version: 1,
            command_id: envelope.command_id.clone(),
            source: self.source.clone(),
            successor_command_id: successor.envelope.command_id.clone(),
            successor_response_id: successor
                .response_id
                .clone()
                .ok_or(CommandLedgerError::Invalid)?,
            request_fingerprint: fingerprint(
                &self.source,
                &envelope.agent_id,
                &self.pair.control.fingerprint()?,
                &successor.envelope.request_fingerprint,
            )?,
        })
    }

    pub fn bind(
        &self,
        pair: AdmittedInterruptingMessage,
        response: AdmittedAgentCommand,
    ) -> Result<AdmittedQueuedInterrupt, CommandLedgerError> {
        self.replay(pair, Some(self.binding_for()?), response)
    }

    pub fn replay(
        &self,
        pair: AdmittedInterruptingMessage,
        binding: Option<QueuedInterruptBinding>,
        response: AdmittedAgentCommand,
    ) -> Result<AdmittedQueuedInterrupt, CommandLedgerError> {
        let pair = self.pair.replay(pair.control, pair.message)?;
        let binding = binding.ok_or(CommandLedgerError::IdempotencyConflict)?;
        if binding.source != self.source {
            return Err(CommandLedgerError::IdempotencyConflict);
        }
        if pair.control.record.receipt.envelope.actor != self.pair.control.command.envelope.actor {
            return Err(CommandLedgerError::NotFound);
        }
        binding.validate(&pair, &response)?;
        Ok(AdmittedQueuedInterrupt {
            pair,
            binding,
            response,
        })
    }
}
