use std::sync::Arc;

use layer2_core::resource_access::{
    AccessError, ResourceAccessError, ResourceAccessService, ResourceAccessStoreError,
};
use layer2_core::sandbox::agent_io::*;
use layer2_core::sandbox::{
    Agent, AgentContextService, AgentOperationError, AgentStatus, Sandbox, SandboxStatus,
};

use crate::AgentOperationService;

use crate::command_entry::{command_entry, CommandEntry};
use crate::execution_policy::{
    authorized_command_route, cached_lineage_route, command_dispatch_result, command_readback_route,
    conflict_target_outcome, current_command_target, interrupt_queue_expired,
    queued_authority_readiness, requested_execution_authority, same_readback_claim,
    trigger_claim_readiness, AuthorizedCommand, AuthorizedCommandRoute, CachedLineage,
    CachedLineageRoute, CommandDispatchAction, CommandDispatchObservation, CommandReadbackRoute,
    ConflictTargetOutcome, QueueLeaseWindow, QueuedAuthorityReadiness, ReadbackClaim,
    TriggerClaimReadiness,
};
use crate::failure_policy::{
    authority_failure, custody_label, operation_failure, AttemptFailure, AuthorityFailure,
    AuthorityFailurePlan, CommandRefusal, CustodyFailure, OperationFailure,
};
use crate::readiness::{
    dispatchable_readback, lineage_readiness, CommandTarget, LineageFacts, LineageReadiness,
    ReadbackIdentity, ReadbackState,
};

pub struct ResourceCommandExecution {
    pub source_guard: Option<Arc<dyn CommandSourceGuard>>,
    pub authority: Arc<dyn AgentCommandAuthorizer>,
    pub access: Arc<ResourceAccessService>,
    pub store: Arc<dyn AgentCommandStore>,
    pub operations: Arc<AgentOperationService>,
    pub context: Arc<AgentContextService>,
}

type CheckedCommandAuthority =
    AuthorizedCommand<Arc<CommandRevivalAuthorization>, CommandExecutionAuthorization>;

impl ResourceCommandExecution {
    // formal: core — Carry the original authorization and require its observed source guard before checking lineage. | execution_policy::authorized_command_route
    pub(super) async fn checked(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<CheckedCommandAuthority, CommandReadiness> {
        command.validate().map_err(|_| CommandReadiness::Retry)?;
        let proof = observe_command_preparation(
            command,
            "command_authorization",
            self.authority
                .authorize_queued_command(&self.access, command),
            authorization_error_kind,
        )
        .await
        .map_err(authority_readiness)?;
        let envelope = &command.receipt.envelope;
        let authorization = match proof {
            QueuedCommandAuthorization::Revive(proof) => AuthorizedCommand::Revive(proof),
            QueuedCommandAuthorization::Execute(authority) => AuthorizedCommand::Execute(authority),
        };
        let authority = match authorized_command_route(
            authorization,
            envelope.continuation.is_some(),
            self.source_guard.as_ref(),
        ) {
            AuthorizedCommandRoute::ReturnRevival(proof) => {
                return Ok(AuthorizedCommand::Revive(proof));
            }
            AuthorizedCommandRoute::RefuseMissingGuard => {
                return Err(CommandReadiness::Reject(
                    CommandFailureCode::AuthorityRevoked,
                ));
            }
            AuthorizedCommandRoute::Execute(authority) => authority,
            AuthorizedCommandRoute::AttachSourceGuard(authority, source) => {
                authority.with_source_guard(source.clone())
            }
        };
        if let Some((agent, parent)) = authority.readiness_target(envelope) {
            let observed = match inspect_lineage_target(agent, parent, command) {
                Ok(()) => CachedLineage::Eligible,
                Err(CommandReadiness::WaitingForActiveTurn) => CachedLineage::WaitingForTurn,
                Err(_) => CachedLineage::Incomplete,
            };
            match cached_lineage_route(
                observed,
                envelope.command == AgentCommand::Interrupt,
                envelope.is_ordinary_append(),
                envelope.has_startup_command_authority(),
                agent.status == AgentStatus::Ready,
                parent.status == SandboxStatus::Active,
            ) {
                CachedLineageRoute::UseCachedLineage => {
                    return Ok(AuthorizedCommand::Execute(authority));
                }
                CachedLineageRoute::WaitForTurn => {
                    return Err(CommandReadiness::WaitingForActiveTurn)
                }
                CachedLineageRoute::InspectCurrentLineage => {}
            }
        }
        self.inspect_target(&authority, command).await?;
        Ok(AuthorizedCommand::Execute(authority))
    }

    // formal: core — Inspect the Agent and Sandbox from the same current authorized snapshot. | execution_policy::current_command_target
    async fn inspect_target(
        &self,
        authority: &CommandExecutionAuthorization,
        command: &AdmittedAgentCommand,
    ) -> Result<(), CommandReadiness> {
        let lineage = authority
            .current_snapshot()
            .await
            .map_err(|error| authority_readiness(error.into()))?
            .lineage;
        let (agent, sandbox) = current_command_target(lineage.agent.as_ref(), &lineage.sandbox)
            .ok_or(CommandReadiness::Retry)?;
        inspect_lineage_target(agent, sandbox, command)
    }
}

// Project the retained core records for the domain readiness rule and map its result to the core API.
fn inspect_lineage_target(
    agent: &Agent,
    sandbox: &Sandbox,
    command: &AdmittedAgentCommand,
) -> Result<(), CommandReadiness> {
    let envelope = &command.receipt.envelope;
    let target = match envelope.command {
        AgentCommand::Message { .. } => CommandTarget::Message {
            startup_authority: envelope.has_startup_command_authority(),
            interactive_followup: envelope.is_interactive_followup(),
        },
        _ => CommandTarget::Control {
            target_turn: command.target_turn,
        },
    };
    let facts = LineageFacts {
        agent: agent.status,
        sandbox: sandbox.status,
        stop_requested: agent.requested_stop_reason.is_some(),
        command_order: command.receipt.agent_order,
        pre_restart_order: agent.work.pre_restart_command_order,
        active_turn: agent.conversation.active_turn,
        unsettled_first_message: agent
            .conversation
            .first_message
            .as_ref()
            .is_some_and(|first| !first.is_terminal()),
        command: target,
    };
    match lineage_readiness(facts) {
        LineageReadiness::Unavailable => Err(CommandReadiness::Reject(
            CommandFailureCode::AgentUnavailable,
        )),
        LineageReadiness::NeedsPreparation => Err(CommandReadiness::NeedsPreparation),
        LineageReadiness::WaitingForActiveTurn => Err(CommandReadiness::WaitingForActiveTurn),
        LineageReadiness::TargetTurnChanged => Err(CommandReadiness::Reject(
            CommandFailureCode::TargetTurnChanged,
        )),
        LineageReadiness::Eligible => Ok(()),
    }
}

// formal: core — Project the admitted actor and first-message evidence for entry routing. | command_entry::command_entry
fn command_entry_for(command: &AdmittedAgentCommand) -> CommandEntry {
    command_entry(
        matches!(command.receipt.envelope.actor, AgentActor::Channel { .. }),
        super::trigger_execution::is_first_message(command),
    )
}

#[async_trait::async_trait]
impl AgentCommandExecution for ResourceCommandExecution {
    // formal: core — Return the readiness from the same checked queued command. | execution_policy::queued_authority_readiness
    async fn check_queued(&self, command: &AdmittedAgentCommand) -> CommandReadiness {
        self.check_queued_with_authority(command).await.0
    }

    // formal: core — Keep the original readiness and its exact resource authorization when supplied. | execution_policy::queued_authority_readiness
    async fn check_queued_with_authority(
        &self,
        command: &AdmittedAgentCommand,
    ) -> (CommandReadiness, Option<QueuedCommandAuthorization>) {
        match command_entry_for(command) {
            CommandEntry::RefuseChannel => {
                return (
                    CommandReadiness::Reject(CommandFailureCode::AuthorityRevoked),
                    None,
                );
            }
            CommandEntry::FirstMessage => {
                let observed = match self.operations.trigger_ready_for_claim(command).await {
                    Ok(()) => Ok(()),
                    Err(error) => match classify(error) {
                        CommandAttempt::Reject(code) => Err(Some(code)),
                        CommandAttempt::Finished
                        | CommandAttempt::Retry
                        | CommandAttempt::RetryAttachment => Err(None),
                    },
                };
                let readiness = match trigger_claim_readiness(observed) {
                    TriggerClaimReadiness::Ready => CommandReadiness::Ready,
                    TriggerClaimReadiness::Retry => CommandReadiness::Retry,
                    TriggerClaimReadiness::Reject(code) => CommandReadiness::Reject(code),
                };
                return (readiness, None);
            }
            CommandEntry::ResourceAuthority => {}
        }
        let observed = self.checked(command).await;
        match queued_authority_readiness(observed) {
            Ok((readiness, proof)) => {
                let readiness = match readiness {
                    QueuedAuthorityReadiness::NeedsPreparation => CommandReadiness::NeedsPreparation,
                    QueuedAuthorityReadiness::Ready => CommandReadiness::Ready,
                };
                let proof = match proof {
                    AuthorizedCommand::Revive(proof) => QueuedCommandAuthorization::Revive(proof),
                    AuthorizedCommand::Execute(proof) => QueuedCommandAuthorization::Execute(proof),
                };
                (readiness, Some(proof))
            }
            Err(readiness) => (readiness, None),
        }
    }

    // formal: core — Delegate to the checked continuation source route for the original revival. | failure_policy::revival_source_route
    async fn prepare_authorized_revival(
        &self,
        proof: Arc<CommandRevivalAuthorization>,
    ) -> Result<(), CommandPreparationError> {
        self.prepare_revival(proof).await
    }

    // formal: core — Observe the original queued preparation through its checked admission. | failure_policy::preparation_gate
    async fn prepare_queued(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        observe_command_preparation(command, "prepare_queued", self.prepare(command), |_| {
            "preparation_failed"
        })
        .await
    }

    async fn execute(&self, command: &AdmittedAgentCommand) -> CommandAttempt {
        self.execute_with_authority(command, None).await
    }

    // Retrieve the latest durable receipt and recheck custody before applying the domain readback rule.
    async fn execute_with_authority(
        &self,
        command: &AdmittedAgentCommand,
        prechecked: Option<CommandExecutionAuthorization>,
    ) -> CommandAttempt {
        match command_entry_for(command) {
            CommandEntry::RefuseChannel => {
                return CommandAttempt::Reject(CommandFailureCode::AuthorityRevoked);
            }
            CommandEntry::FirstMessage => {
                return match self.operations.execute_trigger_claim(command).await {
                    Ok(_) => CommandAttempt::Finished,
                    Err(error) => classify(error),
                };
            }
            CommandEntry::ResourceAuthority => {}
        }
        let prechecked = prechecked.filter(|authority| authority.fence().require_current().is_ok());
        let interrupt_target = prechecked.as_ref().is_some_and(|authority| {
            authority
                .interrupt_readiness_target(&command.receipt.envelope)
                .is_some()
        });
        let lease_window = command
            .work
            .lease
            .as_ref()
            .filter(|_| interrupt_target)
            .map(|lease| {
                let expiry = lease.expires_at.as_str();
                let deadline = command.queue_deadline.as_str();
                let (deadline_second, expiry_second) = if expiry == deadline {
                    (None, None)
                } else {
                    (
                        layer2_core::seconds_from_rfc3339(deadline),
                        layer2_core::seconds_from_rfc3339(expiry),
                    )
                };
                QueueLeaseWindow {
                    expiry,
                    deadline,
                    expiry_second,
                    deadline_second,
                }
            });
        let route = command_readback_route(prechecked.is_some(), interrupt_target, lease_window);
        let authority = match (prechecked, route) {
            // The binding transaction checks the durable lane, command and authority.
            (Some(authority), CommandReadbackRoute::ReuseInterruptClaim) => {
                return self.execute_current(&authority, command).await;
            }
            (Some(authority), CommandReadbackRoute::ReadDurableClaim) => authority,
            _ => {
                let observed = match self.checked(command).await {
                    Ok(authority) => Ok(authority),
                    Err(CommandReadiness::Reject(code)) => Err(Some(code)),
                    Err(_) => Err(None),
                };
                match requested_execution_authority(observed) {
                    Ok(authority) => authority,
                    Err(Some(code)) => return CommandAttempt::Reject(code),
                    Err(None) => return CommandAttempt::Retry,
                }
            }
        };
        // Renewal changes the stored expiry while provider IO is pending. Use
        // that current lease, retaining the exact original claim and receipt.
        let Ok(Some(current)) = self
            .store
            .get_command(&command.receipt.envelope.command_id)
            .await
        else {
            return CommandAttempt::Retry;
        };
        let expected = ReadbackIdentity {
            key: &command.key_sha256,
            target_turn: command.target_turn,
        };
        let observed = ReadbackIdentity {
            key: &current.key_sha256,
            target_turn: current.target_turn,
        };
        let state = ReadbackState {
            valid: current.validate().is_ok(),
            same_receipt: current.receipt == command.receipt,
            same_claim: same_readback_claim(
                command.work.lease.as_ref().map(|lease| readback_claim(&lease.claim)),
                current.work.lease.as_ref().map(|lease| readback_claim(&lease.claim)),
            ),
            dispatched: current.work.dispatch.is_some(),
            terminal: current.status.is_terminal(),
        };
        if !dispatchable_readback(expected, observed, state) {
            return CommandAttempt::Retry;
        }
        self.execute_current(&authority, &current).await
    }
}

// formal: core — Borrow the original two identifiers, holder and fence from the claim. | execution_policy::borrow_readback_claim
fn readback_claim(claim: &CommandClaim) -> ReadbackClaim<'_> {
    crate::execution_policy::borrow_readback_claim(
        &claim.agent_id.0,
        &claim.command_id.0,
        &claim.holder,
        claim.fence,
    )
}

impl ResourceCommandExecution {
    // formal: core — Apply the dispatch cutoff, observed dispatch result and exact conflict recheck. | execution_policy::command_dispatch_result
    async fn execute_current(
        &self,
        authority: &CommandExecutionAuthorization,
        current: &AdmittedAgentCommand,
    ) -> CommandAttempt {
        // Authorization and lease readback can consume the remaining cancel
        // window. A late attempt must leave the selected turn undisturbed.
        if interrupt_timed_out(current) {
            return CommandAttempt::Reject(CommandFailureCode::QueueTimeout);
        }
        let observed = match observe_command_preparation(
            current,
            "command_execution",
            self.operations.execute_resource_claim(authority, current),
            AgentOperationError::code,
        )
        .await
        {
            Ok(_) => CommandDispatchObservation::Completed,
            Err(AgentOperationError::Conflict) => CommandDispatchObservation::Conflict {
                expired: interrupt_timed_out(current),
            },
            Err(error) => CommandDispatchObservation::OtherFailure(error),
        };
        match command_dispatch_result(observed) {
            CommandDispatchAction::Finished => CommandAttempt::Finished,
            CommandDispatchAction::QueueTimeout => {
                CommandAttempt::Reject(CommandFailureCode::QueueTimeout)
            }
            CommandDispatchAction::InspectCurrentTarget => {
                let observed = match self.inspect_target(authority, current).await {
                    Ok(()) => Ok(()),
                    Err(CommandReadiness::Reject(code)) => Err(Some(code)),
                    Err(_) => Err(None),
                };
                match conflict_target_outcome(observed) {
                    ConflictTargetOutcome::Reject(code) => CommandAttempt::Reject(code),
                    ConflictTargetOutcome::Retry => CommandAttempt::Retry,
                }
            }
            CommandDispatchAction::Classify(error) => classify(error),
        }
    }
}

// formal: core — Read the clock and parse the retained queue deadline for an Interrupt. | execution_policy::interrupt_queue_expired
fn interrupt_timed_out(command: &AdmittedAgentCommand) -> bool {
    let interrupt = matches!(command.receipt.envelope.command, AgentCommand::Interrupt);
    let (deadline, observed) = if interrupt {
        let observed = layer2_core::now_rfc3339();
        (
            layer2_core::seconds_from_rfc3339(&command.queue_deadline),
            layer2_core::seconds_from_rfc3339(&observed),
        )
    } else {
        (None, None)
    };
    interrupt_queue_expired(interrupt, deadline, observed)
}

// formal: core — Map the retained core error tags through the proved conversation policy. | failure_policy::operation_failure
pub(super) fn classify(error: AgentOperationError) -> CommandAttempt {
    use AgentOperationError::*;
    // An uncertain attempt still rereads the durable binding before settlement.
    let observed = match error {
        RuntimeAttachmentUnavailable(_) => OperationFailure::AttachmentUnavailable,
        Budget(reason) => OperationFailure::Budget(reason),
        SessionCapacityUnavailable => OperationFailure::CapacityUnavailable,
        Connection(layer2_core::sandbox::SandboxCredentialPrerequisiteError::SetupRequired) => {
            OperationFailure::CredentialSetupRequired
        }
        Connection(
            layer2_core::sandbox::SandboxCredentialPrerequisiteError::ConnectionsRequired {
                ..
            },
        ) => OperationFailure::ConnectionsRequired,
        Forbidden => OperationFailure::Forbidden,
        NotFound => OperationFailure::MissingAgent,
        StatusConflict { status } => OperationFailure::StatusConflict {
            live: status.is_live(),
        },
        NoActiveTurn | PreviousTurnConflict | ApprovalNotPending { .. } => {
            OperationFailure::StaleTarget
        }
        CapabilityUnsupported { .. }
        | ContentUnsupported
        | InvalidRequest(_)
        | LogCapacityExceeded => OperationFailure::InvalidOperation,
        _ => OperationFailure::Temporary,
    };
    match operation_failure(observed) {
        AttemptFailure::Retry => CommandAttempt::Retry,
        AttemptFailure::RetryAttachment => CommandAttempt::RetryAttachment,
        AttemptFailure::Reject(reason) => CommandAttempt::Reject(project_command_refusal(reason)),
    }
}

pub(super) fn project_command_refusal(
    reason: CommandRefusal<layer2_core::budget::BudgetError>,
) -> CommandFailureCode {
    match reason {
        CommandRefusal::Budget(reason) => CommandFailureCode::from_budget(reason),
        CommandRefusal::SessionCapacity => CommandFailureCode::SessionCapacityUnavailable,
        CommandRefusal::CredentialSetup => CommandFailureCode::CredentialSetupRequired,
        CommandRefusal::Connections => CommandFailureCode::ConnectionsRequired,
        CommandRefusal::AuthorityRevoked => CommandFailureCode::AuthorityRevoked,
        CommandRefusal::AgentUnavailable => CommandFailureCode::AgentUnavailable,
        CommandRefusal::TargetTurnChanged => CommandFailureCode::TargetTurnChanged,
        CommandRefusal::ExecutionFailed => CommandFailureCode::ExecutionFailed,
    }
}

pub(super) fn project_custody_failure(error: &CommandAuthorizationError) -> CustodyFailure {
    match error {
        CommandAuthorizationError::Revoked => CustodyFailure::Revoked,
        CommandAuthorizationError::Unavailable => CustodyFailure::Unavailable,
        CommandAuthorizationError::RenewalRequired => CustodyFailure::RenewalRequired,
    }
}

// formal: core — Map the retained core error tags through the proved conversation policy. | failure_policy::authority_failure
pub(super) fn authority_readiness(error: ResourceCommandAuthorizationError) -> CommandReadiness {
    let observed = match error {
        ResourceCommandAuthorizationError::Custody(error) => {
            AuthorityFailure::Custody(project_custody_failure(&error))
        }
        ResourceCommandAuthorizationError::Resource(ResourceAccessError::Access(
            AccessError::NotFound,
        )) => AuthorityFailure::AccessTargetMissing,
        ResourceCommandAuthorizationError::Resource(ResourceAccessError::Access(
            AccessError::RevalidationRequired,
        )) => AuthorityFailure::AccessRevalidationRequired,
        ResourceCommandAuthorizationError::Resource(ResourceAccessError::Access(_)) => {
            AuthorityFailure::AccessDenied
        }
        ResourceCommandAuthorizationError::Resource(ResourceAccessError::Store(
            ResourceAccessStoreError::NotFound,
        )) => AuthorityFailure::StoreTargetMissing,
        _ => AuthorityFailure::DependencyUnavailable,
    };
    match authority_failure(observed) {
        AuthorityFailurePlan::Retry => CommandReadiness::Retry,
        AuthorityFailurePlan::AgentUnavailable => {
            CommandReadiness::Reject(CommandFailureCode::AgentUnavailable)
        }
        AuthorityFailurePlan::AuthorityRevoked => {
            CommandReadiness::Reject(CommandFailureCode::AuthorityRevoked)
        }
    }
}

// formal: core — Map the retained core error tags through the proved conversation policy. | failure_policy::custody_label
pub(super) fn authorization_error_kind(error: &ResourceCommandAuthorizationError) -> &'static str {
    match error {
        ResourceCommandAuthorizationError::Custody(error) => {
            custody_label(project_custody_failure(error))
        }
        ResourceCommandAuthorizationError::Resource(error) => command_access_error_kind(error),
    }
}

#[cfg(test)]
#[path = "execution_tests.rs"]
mod session_capacity_tests;
