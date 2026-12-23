use crate::resource_access::{
    AuthorizedResource, ResourceAccessError, ResourceCapability, ResourceTarget,
};
use sha2::{Digest, Sha256};

use super::super::{
    queued_cancellation::reservation::validate_source, AdmittedInterruptingMessage, AgentActor,
    AgentCommand, AgentCommandService, CommandAdmissionError, CommandLedgerError,
    InterruptingMessageReservation, QueuedCancellationTarget, TargetedControlError,
};
use super::{priority_message, QueuedInterruptReservation};

impl InterruptingMessageReservation {
    pub(in crate::sandbox::agent_io) fn scope_queued_key(&mut self) {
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

impl AgentCommandService {
    pub(in crate::sandbox::agent_io) async fn queued_successor(
        &self,
        authorized: &AuthorizedResource,
        actor: &AgentActor,
        source: &QueuedCancellationTarget,
        turn_sequence: u64,
    ) -> Result<(AgentCommand, String), TargetedControlError> {
        if !self.store.supports_queued_interrupt() {
            return Err(TargetedControlError::CapabilityUnsupported);
        }
        let agent = authorized
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let resource = ResourceTarget::Agent {
            agent_id: agent.id.clone(),
        };
        let owner = authorized
            .snapshot
            .scope(&resource)
            .map_err(ResourceAccessError::from)
            .map_err(CommandAdmissionError::from)?
            .owner;
        let capability = ResourceCapability::OperateAgent;
        let result = self
            .with_authority_bound(
                authorized,
                capability,
                self.store.get_command(&source.source_command_id),
            )
            .await;
        self.fence(authorized, &resource, capability).await?;
        let record = result??.ok_or(CommandLedgerError::NotFound)?;
        validate_source(agent, &owner, &record, &source.response_id)?;
        if &record.receipt.envelope.actor != actor
            || record.receipt.envelope.command_id != source.source_command_id
        {
            return Err(CommandLedgerError::NotFound.into());
        }
        // A prior success has already cancelled this input. Defer mutable
        // source checks until both permanent keys have been compared.
        Ok((
            priority_message(&record, turn_sequence)?,
            record.queue_deadline,
        ))
    }

    pub(in crate::sandbox::agent_io) async fn reserve_queued_successor(
        &self,
        pair: &InterruptingMessageReservation,
        source: &QueuedCancellationTarget,
    ) -> Result<AdmittedInterruptingMessage, TargetedControlError> {
        let request = QueuedInterruptReservation {
            pair: pair.clone(),
            source: source.clone(),
        };
        request.validate()?;
        // A funding hold binds the original key, command and response. The
        // successor has a new identity and cannot spend that hold. A permanent
        // control receipt permits only replay of the existing three records.
        if let Err(reason) = self.require_unfunded_admission() {
            if self
                .store
                .lookup_targeted_control(pair.control.clone())
                .await?
                .is_none()
            {
                return Err(CommandAdmissionError::Input(reason).into());
            }
        }
        let result = self.store.reserve_queued_interrupt(request.clone()).await?;
        Ok(request
            .replay(result.pair, Some(result.binding), result.response)?
            .pair)
    }
}
