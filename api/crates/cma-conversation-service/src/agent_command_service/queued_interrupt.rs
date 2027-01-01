use super::{
    admission_rules::own_command, queue_rules::unpaid_refusal, reading_rules::same_actor,
    record::actor as actor_view, *,
};

impl AgentCommandService {
    // formal: core — Turn a queued message of the same actor into the message that follows the Stop. | ResourceAccessService and AgentCommandStore | The record is fenced and checked against the Agent before the actor is compared. Also decided by agent_command_service::admission_rules::own_command. | agent_command_service::reading_rules::same_actor
    pub(super) async fn queued_successor(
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
        validate_queued_source(agent, &owner, &record, &source.response_id)?;
        if !same_actor(
            actor_view(&record.receipt.envelope.actor),
            actor_view(actor),
        ) {
            return Err(CommandLedgerError::NotFound.into());
        }
        if !own_command(
            record.receipt.envelope.command_id.as_str(),
            source.source_command_id.as_str(),
        ) {
            return Err(CommandLedgerError::NotFound.into());
        }
        // A prior success has already cancelled this input. Defer mutable
        // source checks until both permanent keys have been compared.
        Ok((
            priority_message(&record, turn_sequence)?,
            record.queue_deadline,
        ))
    }

    // formal: core — Reserve the Stop with a queued message. | AgentCommandStore | Without money only the earlier receipt of this Stop is returned. | agent_command_service::queue_rules::unpaid_refusal
    pub(super) async fn reserve_queued_successor(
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
            let admitted = self
                .store
                .lookup_targeted_control(pair.control.clone())
                .await?;
            if unpaid_refusal(true, admitted.is_some()) {
                return Err(CommandAdmissionError::Input(reason).into());
            }
        }
        let result = self.store.reserve_queued_interrupt(request.clone()).await?;
        Ok(request
            .replay(result.pair, Some(result.binding), result.response)?
            .pair)
    }
}
