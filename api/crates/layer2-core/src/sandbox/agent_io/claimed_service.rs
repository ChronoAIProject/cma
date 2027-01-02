use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_claim_access, ClaimAccess, ClaimAccessStep, TurnOwner,
};

use crate::sandbox::{AgentMessageOutcome, AgentOperationError, AgentOperationService};
use crate::{now_rfc3339, Caller};

use super::{AdmittedAgentCommand, AgentActor, AgentCommand, AgentOwner, CommandClaim, CommandExecutionAuthorization};

impl AgentOperationService {
    /// Execute under current resource policy while retaining the authenticated
    /// actor. Both the dispatch transaction and the ordered writer check this
    /// same nonrenewing proof; outcome recording needs no renewed permission.
    // formal: blocked — Check the source, the command ledger and the execution fence before sending. | Live authority, ledger validation and asynchronous input execution | turn_claim_access orders the observed checks and claim_for_execution checks the current lease. | sandbox::agent_reads_tests::command_admission_tests::execution::revocation_during_runtime_lookup_fences_binding_and_final_writer
    pub async fn execute_resource_claim(
        &self,
        authority: &CommandExecutionAuthorization,
        command: &AdmittedAgentCommand,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        let source = ClaimAccess::Source { allowed: authority.require_source_guard().is_ok() };
        if turn_claim_access(source) != ClaimAccessStep::ValidateLedger {
            return Err(AgentOperationError::Forbidden);
        }
        validate_ledger(command)?;
        let access = ClaimAccess::Envelope {
            allowed: authority.fence().require_envelope(&command.receipt.envelope).is_ok(),
        };
        if turn_claim_access(access) != ClaimAccessStep::ReadLease {
            return Err(AgentOperationError::Forbidden);
        }
        let claim = claim_for_execution(command)?;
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
                effective_input(command)?,
                Some(command),
            )
            .await
    }

    /// Execute one claimed personal command using the authenticated caller.
    /// Organization and channel execution require their own fresh authorization.
    /// The conversation store checks the durable input and claim atomically.
    // formal: blocked — Verify personal command authority before funding and executing a claimed input. | Ledger validation, funding and asynchronous input execution | turn_claim_access requires the original personal owner and direct subject. | sandbox::agent_operation_tests::command_work_tests::channel_attribution_cannot_impersonate_a_personal_caller
    pub async fn execute_claimed_command(
        &self,
        caller: &Caller,
        command: &AdmittedAgentCommand,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        validate_ledger(command)?;
        let envelope = &command.receipt.envelope;
        let access = ClaimAccess::Personal {
            caller: caller.subject.as_str(),
            owner: match &envelope.owner {
                AgentOwner::Person { subject } => TurnOwner::Person(subject.as_str()),
                AgentOwner::Organization { subject } => TurnOwner::Organization(subject.as_str()),
            },
            direct_subject: match &envelope.actor {
                AgentActor::Human { subject } | AgentActor::Api { subject, delegation_id: None } => {
                    Some(subject.as_str())
                }
                _ => None,
            },
            continuation: envelope.continuation.is_some(),
        };
        if turn_claim_access(access) != ClaimAccessStep::ReadLease {
            return Err(AgentOperationError::Forbidden);
        }
        let claim = claim_for_execution(command)?;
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
                effective_input(command)?,
                Some(command),
            )
            .await
    }
}

// formal: blocked — Validate the complete stored command before checking its authority. | Layer 2 ledger integrity | turn_claim_access preserves a corrupt ledger refusal. | sandbox::agent_operation_tests::command_work_tests::personal_claim_checks_ledger_then_actor_before_the_lease
fn validate_ledger(command: &AdmittedAgentCommand) -> Result<(), AgentOperationError> {
    let ledger = ClaimAccess::Ledger { valid: command.validate().is_ok() };
    if turn_claim_access(ledger) != ClaimAccessStep::CheckAuthority {
        return Err(AgentOperationError::Corrupt("command ledger is invalid".into()));
    }
    Ok(())
}

// formal: blocked — Read the live claim before checking whether the dispatch was already written. | Wall clock and ledger validation | turn_claim_access checks lease presence and retained dispatch. turn_held decides live custody. | sandbox::agent_operation_tests::command_work_tests::expired_or_replaced_claim_never_reaches_runtime
fn claim_for_execution(command: &AdmittedAgentCommand) -> Result<&CommandClaim, AgentOperationError> {
    let lease = ClaimAccess::Lease { present: command.work.lease.is_some() };
    if turn_claim_access(lease) != ClaimAccessStep::CheckLease {
        return Err(AgentOperationError::Conflict);
    }
    let claim = command.work.lease.as_ref().map(|lease| &lease.claim)
        .ok_or(AgentOperationError::Conflict)?;
    let held = ClaimAccess::Held {
        valid: command.require_claim(claim, &now_rfc3339()).is_ok(),
        dispatched: command.work.dispatch.is_some(),
    };
    if turn_claim_access(held) != ClaimAccessStep::Fund {
        return Err(AgentOperationError::Conflict);
    }
    Ok(claim)
}

// formal: blocked — Read the effective input after funding the claimed command. | Layer 2 queued input revision | The memory queued-input edit test exercises the retained revision. turn_claim_access returns Conflict for an invalid input. | sandbox::agent_operation_tests::command_work_tests::dispatch_commits_exact_command_before_runtime_input_and_cannot_be_replayed
fn effective_input(command: &AdmittedAgentCommand) -> Result<AgentCommand, AgentOperationError> {
    let input = command.effective_command();
    let check = ClaimAccess::Effective { valid: input.is_ok() };
    if turn_claim_access(check) != ClaimAccessStep::Execute {
        return Err(AgentOperationError::Conflict);
    }
    input.map_err(|_| AgentOperationError::Conflict)
}
