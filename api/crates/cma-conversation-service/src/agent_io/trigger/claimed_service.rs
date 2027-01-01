use crate::agent_operation_service::{AgentMessageOutcome, AgentOperationService};
use crate::operation_admission::rules::{
    capability_operation_result, trigger_readiness_current, trigger_ready_without_dispatch,
};
use layer2_core::sandbox::agent_io::{
    agent_input_into_text, is_bound_trigger_first, AdmittedAgentCommand, AgentCommand,
    TriggerExecutionAuthorization,
};
use layer2_core::sandbox::{operation_store_error, AgentOperationError};
use layer2_core::{now_rfc3339, RuntimeCapability};

impl AgentOperationService {
    /// Admit only a readiness check. Actual execution obtains a new live proof
    /// after the command worker atomically selects its replacement claim.
    // formal: core — Return readiness only if the reply precedes its original deadline. | operation_admission::rules::trigger_readiness_current
    pub async fn trigger_ready_for_claim(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<(), AgentOperationError> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        tokio::time::timeout_at(deadline, self.store.trigger_ready_for_claim(command))
            .await
            .map_err(|_| AgentOperationError::Conflict)?
            .map_err(operation_store_error)?;
        let remaining = deadline.checked_duration_since(tokio::time::Instant::now());
        if !trigger_readiness_current(remaining.map(|duration| duration.as_nanos())) {
            return Err(AgentOperationError::Conflict);
        }
        Ok(())
    }

    // formal: no decision — Pass the original Store and claimed command directly to the Trigger authorization constructor.
    pub async fn authorize_trigger_claim(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<TriggerExecutionAuthorization, AgentOperationError> {
        TriggerExecutionAuthorization::new(self.store.clone(), command).await
    }
    // formal: core — Keep the live Trigger binding behind the original Ready and no-dispatch checks. | operation_admission::rules::trigger_ready_without_dispatch
    pub async fn execute_trigger_claim(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        let authority = self.authorize_trigger_claim(command).await?;
        let proof = authority.current_proof().await?;
        let current = proof.agent().clone();
        let claim = command
            .work
            .lease
            .as_ref()
            .ok_or(AgentOperationError::Conflict)?
            .claim
            .clone();
        command
            .require_claim(&claim, &now_rfc3339())
            .map_err(|_| AgentOperationError::Conflict)?;
        if !trigger_ready_without_dispatch(current.status, command.work.dispatch.as_ref())
            || !is_bound_trigger_first(command, &current)
        {
            return Err(AgentOperationError::Conflict);
        }
        let AgentCommand::Message {
            input, metadata, ..
        } = &command.receipt.envelope.command
        else {
            return Err(AgentOperationError::Forbidden);
        };
        let text = agent_input_into_text(input.clone())?;
        self.validate_message(&text)?;
        capability_operation_result(
            current.capabilities.require([RuntimeCapability::Conversation]),
        )?;
        self.require_dispatch_available(&current)?;
        let sandbox = self.connected_parent(&current, None).await?;
        let (parent, queues) = self.check_parent_admission(&current, &sandbox)?;
        if queues {
            return Err(AgentOperationError::Conflict);
        }
        let service = Self {
            settings_authority: None,
            command_claim: Some(claim),
            execution_authority: None,
            trigger_authority: Some(authority),
            skill_upgrades_enabled: self.skill_upgrades_enabled,
            model_credit_required: self.model_credit_required,
            model_funding: self.model_funding.clone(),
            funded_message: self.funded_message.clone(),
            instruction_policy: self.instruction_policy.clone(),
            connections: self.connections.clone(),
            store: self.store.clone(),
            runtimes: self.runtimes.clone(),
        };
        let prepared = service
            .fence_message(current, text, parent, metadata.clone(), None)
            .await?;
        service
            .dispatch_prepared(prepared)
            .await
            .map(AgentMessageOutcome::Dispatched)
    }
}
