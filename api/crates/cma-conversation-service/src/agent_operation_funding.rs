use super::super::agent_operation_dispatch::PreparedAgentOperation;
use layer2_core::sandbox::agent_io::{command_dispatch_guard, AdmittedAgentCommand, AgentCommand};
use layer2_core::sandbox::model_credit::funding_phase::{
    current_funded_dispatch, funding_claim_route, FundingClaimRoute, FundingDispatchTarget,
};
use layer2_core::sandbox::model_credit::{Effect, FundingError};
use layer2_core::sandbox::Sandbox;
use super::*;
use crate::operation_funding::rules::{
    funded_parent, funding_check, funding_outcome, FundingCheck, FundingEvidence, FundingOutcome,
};
use layer2_core::sandbox::{
    AgentRuntimeInputError as AdapterError,
    AgentRuntimeInputGuard as ConversationInputGuard,
    AgentRuntimeSendOutcome as ConversationSendOutcome,
};

impl AgentOperationService {
    // formal: no decision — Retain the supplied funding port on the operation receiver.
    pub fn with_model_funding(&self, funding: Option<Arc<AgentTurnFunding>>) -> Arc<Self> {
        Arc::new(Self {
            model_funding: funding,
            ..self.clone()
        })
    }

    // formal: core — Only a command requiring credit consults the admitted funding identity. | layer2_core::sandbox::model_credit::funding_phase::funding_claim_route
    pub(crate) fn funded_claim(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<Option<FundedAgentMessage>, AgentOperationError> {
        match funding_claim_route(
            self.model_credit_required,
            matches!(
                command.receipt.envelope.command,
                AgentCommand::Message { .. }
            ),
            self.model_funding.is_some(),
        ) {
            FundingClaimRoute::NoFundingNeeded => Ok(None),
            FundingClaimRoute::FundingUnavailable => {
                Err(AgentOperationError::ModelFundingUnsupported)
            }
            FundingClaimRoute::RequireFundedMessage => {
                Ok(Some(FundedAgentMessage::admitted(command)?))
            }
        }
    }

    // formal: core — Check the original admitted message only with its configured funding port. | operation_funding::rules::funding_check
    pub(crate) async fn check_model_funding(
        &self,
        agent: &Agent,
    ) -> Result<(), AgentOperationError> {
        let (funding, message) = match funding_check(
            self.model_credit_required,
            self.model_funding.as_ref(),
            self.funded_message.as_ref(),
        ) {
            FundingCheck::Skip => return Ok(()),
            FundingCheck::Unsupported => return Err(AgentOperationError::ModelFundingUnsupported),
            FundingCheck::Check { funding, message } => (funding, message),
        };
        let sandbox = self.funding_sandbox(agent).await?;
        funding.check_message(message, agent, &sandbox).await?;
        Ok(())
    }

    // formal: core — Require the original Agent owner on the fetched Sandbox. | operation_funding::rules::funded_parent
    async fn funding_sandbox(
        &self,
        agent: &Agent,
    ) -> Result<Sandbox, AgentOperationError> {
        let sandbox = SandboxStore::get_sandbox(self.store.as_ref(), &agent.sandbox_id)
            .await
            .map_err(operation_store_error)?
            .ok_or(AgentOperationError::NotFound)?;
        if funded_parent(agent.owner.as_str(), sandbox.owner.as_str()) {
            Ok(sandbox)
        } else {
            Err(AgentOperationError::NotFound)
        }
    }

    // formal: core — Resolve the admitted funding result through the original settlement and readback order. | operation_funding::rules::funding_outcome
    pub(crate) async fn send_funded(
        &self,
        prepared: &PreparedAgentOperation,
    ) -> ConversationSendOutcome {
        let result = async {
            let funding = self
                .model_funding
                .as_ref()
                .ok_or(FundingError::Unsupported)?;
            let message = self
                .funded_message
                .as_ref()
                .ok_or(FundingError::Unsupported)?;
            let agent = self
                .store
                .get_agent(&prepared.target.agent_id)
                .await
                .map_err(|_| FundingError::Unavailable)?
                .ok_or(FundingError::BindingChanged)?;
            let expected = FundingDispatchTarget {
                runtime_generation: prepared.target.runtime_generation,
                operation_sequence: prepared.operation_sequence,
            };
            let observed_operation = agent.conversation.operation.as_ref().map(|operation| {
                (
                    operation.sequence,
                    operation.state == AgentOperationDelivery::DispatchFenced,
                )
            });
            if !current_funded_dispatch(
                expected,
                agent.conversation.runtime_generation,
                observed_operation,
            ) {
                return Err(FundingError::BindingChanged);
            }
            let sandbox = self
                .funding_sandbox(&agent)
                .await
                .map_err(|_| FundingError::Unavailable)?;
            if let Some(authority) = &self.execution_authority {
                command_dispatch_guard(
                    authority.clone(),
                    prepared.target.clone(),
                    prepared.operation_sequence,
                    prepared.turn_sequence,
                )
                .check()
                .await
                .map_err(|_| FundingError::BindingChanged)?;
            }
            funding
                .dispatch_message(message, &agent, &sandbox, prepared.target.clone())
                .await
        }
        .await;
        match funding_outcome(funding_evidence(result), None) {
            FundingOutcome::Confirm => ConversationSendOutcome::WriteConfirmed,
            FundingOutcome::RefuseBeforeWrite(detail) => ConversationSendOutcome::PreWriteFailure(
                AdapterError::PromptNotWritten(detail.into()),
            ),
            FundingOutcome::Reconcile(error) => self.resolve_failed_funded_send(error.to_string()).await,
            FundingOutcome::Ambiguous => unreachable!("an initial funding result cannot report readback failure"),
        }
    }

    // formal: core — Preserve the original failure detail unless the verified readback confirms the write or remains uncertain. | operation_funding::rules::funding_outcome
    pub(crate) async fn resolve_failed_funded_send(
        &self,
        reason: String,
    ) -> ConversationSendOutcome {
        let outcome = match (&self.model_funding, &self.funded_message) {
            (Some(funding), Some(message)) => funding.resolve_failed_dispatch(message).await,
            _ => Err(FundingError::ReconciliationRequired),
        };
        match funding_outcome(funding_evidence(outcome), Some(&reason)) {
            FundingOutcome::Confirm => ConversationSendOutcome::WriteConfirmed,
            FundingOutcome::RefuseBeforeWrite(detail) => ConversationSendOutcome::PreWriteFailure(
                AdapterError::PromptNotWritten(detail.into()),
            ),
            FundingOutcome::Ambiguous => ConversationSendOutcome::Ambiguous(AdapterError::Unavailable(
                FundingError::ReconciliationRequired.to_string(),
            )),
            FundingOutcome::Reconcile(_) => unreachable!("funding readback is attempted once"),
        }
    }
}

// formal: no decision — Carry the original gateway outcome tag and error.
fn funding_evidence<E>(result: Result<Effect, E>) -> FundingEvidence<E> {
    match result {
        Ok(Effect::Finished { .. }) => FundingEvidence::Finished,
        Ok(Effect::NotStarted) => FundingEvidence::NotStarted,
        Err(error) => FundingEvidence::ReadbackFailed(error),
    }
}
