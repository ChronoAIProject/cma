use crate::agent_operation_service::{AgentMessageOutcome, AgentOperationService};
use layer2_core::sandbox::AgentOperationError;
use layer2_core::{now_rfc3339, Caller};

use crate::claimed_service_rules::rules::{
    admitted_claim, deferred_claim, personal_claim, CallerSubject, ClaimAdmission,
    DeferredClaimRefusal, StoredActor, StoredOwner,
};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentActor, AgentCommandAuthorizer, AgentOwner,
    CommandExecutionAuthorization, DeferredCommandError,
};

impl AgentOperationService {
    /// Fresh authority followed by the existing atomic dispatch fence. This
    /// entry point never treats a recovered response as permission to resend.
    // formal: core — Validate the ledger and check dispatch custody before requesting live authority. | claimed_service_rules::rules::deferred_claim
    pub async fn execute_authorized_claim(
        &self,
        authorizer: &dyn AgentCommandAuthorizer,
        command: &AdmittedAgentCommand,
    ) -> Result<AgentMessageOutcome, DeferredCommandError> {
        deferred_claim(command.validate(), command.work.dispatch.as_ref(), command.status)
            .map_err(|refusal| match refusal {
                DeferredClaimRefusal::Corrupt => {
                    AgentOperationError::Corrupt("command ledger is invalid".into())
                }
                DeferredClaimRefusal::Conflict => AgentOperationError::Conflict,
            })?;
        let caller = authorizer
            .authorize_command(&command.receipt.envelope)
            .await?;
        // execute_claimed_command rechecks time after potentially slow provider
        // IO. The transaction also proves the claim still owns the durable lane.
        Ok(self.execute_claimed_command(&caller, command).await?)
    }

    /// Execute under current resource policy while retaining the authenticated
    /// actor. Both the dispatch transaction and the ordered writer check this
    /// same nonrenewing proof; outcome recording needs no renewed permission.
    // formal: core — Execute only the validated claim without a prior dispatch. | claimed_service_rules::rules::admitted_claim
    pub async fn execute_resource_claim(
        &self,
        authority: &CommandExecutionAuthorization,
        command: &AdmittedAgentCommand,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        authority
            .require_source_guard()
            .map_err(|_| AgentOperationError::Forbidden)?;
        command
            .validate()
            .map_err(|_| AgentOperationError::Corrupt("command ledger is invalid".into()))?;
        authority
            .fence()
            .require_envelope(&command.receipt.envelope)
            .map_err(|_| AgentOperationError::Forbidden)?;
        let claim = command
            .work
            .lease
            .as_ref()
            .map(|lease| &lease.claim)
            .ok_or(AgentOperationError::Conflict)?;
        let checked = command.require_claim(claim, &now_rfc3339()).map(|_| claim);
        let ClaimAdmission::Execute(claim) =
            admitted_claim(checked, command.work.dispatch.as_ref())
        else {
            return Err(AgentOperationError::Conflict);
        };
        let service = Self {
            settings_authority: None,
            command_claim: Some(claim.clone()),
            execution_authority: Some(authority.clone()),
            trigger_authority: None,
            skill_upgrades_enabled: self.skill_upgrades_enabled,
            model_credit_required: self.model_credit_required,
            model_funding: self.model_funding.clone(),
            funded_message: self.funded_claim(command)?,
            instruction_policy: self.instruction_policy.clone(),
            connections: self.connections.clone(),
            store: self.store.clone(),
            runtimes: self.runtimes.clone(),
        };
        service
            .execute_input(
                authority.caller(),
                &command.receipt.envelope.agent_id,
                command
                    .effective_command()
                    .map_err(|_| AgentOperationError::Conflict)?,
                Some(command),
            )
            .await
    }

    /// Execute one claimed personal command using the authenticated caller.
    /// Organization and channel execution require their own fresh authorization.
    /// The conversation store checks the durable input and claim atomically.
    // formal: core — Match the stored actor and owner to the authenticated personal caller. | claimed_service_rules::rules::personal_claim
    pub async fn execute_claimed_command(
        &self,
        caller: &Caller,
        command: &AdmittedAgentCommand,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        command
            .validate()
            .map_err(|_| AgentOperationError::Corrupt("command ledger is invalid".into()))?;
        let envelope = &command.receipt.envelope;
        let owner = match &envelope.owner {
            AgentOwner::Person { subject } => StoredOwner::Person(subject.as_str()),
            AgentOwner::Organization { .. } => StoredOwner::Organization,
        };
        let actor = match &envelope.actor {
            AgentActor::Human { subject } => StoredActor::Human(subject.as_str()),
            AgentActor::Api {
                subject,
                delegation_id,
            } => StoredActor::Api {
                subject: subject.as_str(),
                delegation: delegation_id.as_deref(),
            },
            AgentActor::Trigger { .. } => StoredActor::Trigger,
            AgentActor::Channel { .. } => StoredActor::Channel,
        };
        if !personal_claim(
            CallerSubject(caller.subject.as_str()),
            owner,
            actor,
            envelope.continuation.as_ref(),
        ) {
            return Err(AgentOperationError::Forbidden);
        }
        let claim = command
            .work
            .lease
            .as_ref()
            .map(|lease| &lease.claim)
            .ok_or(AgentOperationError::Conflict)?;
        let checked = command.require_claim(claim, &now_rfc3339()).map(|_| claim);
        let ClaimAdmission::Execute(claim) =
            admitted_claim(checked, command.work.dispatch.as_ref())
        else {
            return Err(AgentOperationError::Conflict);
        };
        let service = Self {
            settings_authority: None,
            command_claim: Some(claim.clone()),
            execution_authority: None,
            trigger_authority: None,
            skill_upgrades_enabled: self.skill_upgrades_enabled,
            model_credit_required: self.model_credit_required,
            model_funding: self.model_funding.clone(),
            funded_message: self.funded_claim(command)?,
            instruction_policy: self.instruction_policy.clone(),
            connections: self.connections.clone(),
            store: self.store.clone(),
            runtimes: self.runtimes.clone(),
        };
        service
            .execute_input(
                caller,
                &envelope.agent_id,
                command
                    .effective_command()
                    .map_err(|_| AgentOperationError::Conflict)?,
                Some(command),
            )
            .await
    }
}
