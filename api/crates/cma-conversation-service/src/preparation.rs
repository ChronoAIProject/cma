use layer2_core::now_rfc3339;
use layer2_core::sandbox::agent_io::*;
use layer2_core::sandbox::{AgentContextError, SandboxLifecycleCommandError};

use super::execution::{
    authority_readiness, authorization_error_kind, project_command_refusal,
    project_custody_failure, ResourceCommandExecution,
};
use crate::failure_policy::{
    context_failure, preparation_gate, preparation_readiness_failure, revival_guard_plan,
    revival_source_route, ContextFailure, PreparationFailure, PreparationGate, PreparationReadiness,
    RevivalGuardPlan, RevivalSourceRoute,
};
use crate::readiness::{preparation_route, PreparationRoute};

impl ResourceCommandExecution {
    // formal: core — Use the original claim and deadline observations before authorizing revival. | failure_policy::preparation_gate
    pub(super) async fn prepare(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        use CommandPreparationError as Error;
        let envelope = &command.receipt.envelope;
        let route = preparation_route(
            matches!(envelope.actor, AgentActor::Channel { .. }),
            super::trigger_execution::is_first_message(command),
            matches!(envelope.command, AgentCommand::Message { .. }),
            envelope.has_startup_command_authority(),
        );
        match route {
            PreparationRoute::RefuseChannel => {
                return Err(Error::Rejected(CommandFailureCode::AuthorityRevoked));
            }
            PreparationRoute::NoPreparation => return Ok(()),
            PreparationRoute::RecheckStartup => {
                // Startup already ran under its Create and released this exact command.
                self.checked(command).await.map_err(readiness_error)?;
                return Ok(());
            }
            PreparationRoute::AuthorizeRevival => {}
        }
        let valid = command.validate().is_ok();
        let (awaiting_claim, expired) = if valid {
            let now = now_rfc3339();
            (command.awaiting_claim(&now), command.queue_expired(&now))
        } else {
            (false, false)
        };
        match preparation_gate(valid, awaiting_claim, expired) {
            PreparationGate::InvalidCommand => {
                return Err(Error::Rejected(CommandFailureCode::ExecutionFailed))
            }
            PreparationGate::ClaimChanged => return Err(Error::StateChanged),
            PreparationGate::Authorize => {}
        }
        // Revival authorization already verifies retained custody and Agent/Sandbox
        // access; `revive_for_command` reads one snapshot for target/prerequisite
        // checks and scheduling, and commit fences the exact command row in Mongo.
        let authority = observe_command_preparation(
            command,
            "revival_authorization",
            self.authority
                .authorize_command_revival(&self.access, command),
            authorization_error_kind,
        )
        .await
        .map_err(|error| readiness_error(authority_readiness(error)))?;
        self.prepare_revival(authority).await
    }

    // formal: core — Check the exact continuation source before preparing the original revival. | failure_policy::revival_source_route
    pub(super) async fn prepare_revival(
        &self,
        authority: std::sync::Arc<CommandRevivalAuthorization>,
    ) -> Result<(), CommandPreparationError> {
        use CommandPreparationError as Error;
        let command = authority.command();
        let envelope = &command.receipt.envelope;
        match revival_source_route(envelope.continuation.is_some(), self.source_guard.as_ref()) {
            RevivalSourceRoute::Ordinary => {}
            RevivalSourceRoute::MissingGuard => {
                return Err(Error::Rejected(CommandFailureCode::AuthorityRevoked));
            }
            RevivalSourceRoute::Check(source) => {
                let observed = source.check(envelope).await.err();
                match revival_guard_plan(true, observed.as_ref().map(project_custody_failure)) {
                    RevivalGuardPlan::Continue => {}
                    RevivalGuardPlan::AuthorityRevoked => {
                        return Err(Error::Rejected(CommandFailureCode::AuthorityRevoked));
                    }
                    RevivalGuardPlan::AgentUnavailable => {
                        return Err(Error::Rejected(CommandFailureCode::AgentUnavailable));
                    }
                    RevivalGuardPlan::AuthorityUnavailable => {
                        return Err(Error::AuthorityUnavailable);
                    }
                }
            }
        }
        self.context
            .prepare_command_input(authority)
            .await
            .map_err(context_error)
    }
}

// formal: core — Map the retained core error tags through the proved conversation policy. | failure_policy::preparation_readiness_failure
fn readiness_error(readiness: CommandReadiness) -> CommandPreparationError {
    let observed = match readiness {
        CommandReadiness::Reject(code) => PreparationReadiness::Refused(code),
        CommandReadiness::WaitingForActiveTurn | CommandReadiness::WaitingForAttachment => {
            PreparationReadiness::Waiting
        }
        _ => PreparationReadiness::Retry,
    };
    project_preparation_failure(preparation_readiness_failure(observed))
}

// formal: core — Map the retained core error tags through the proved conversation policy. | failure_policy::context_failure
fn context_error(error: AgentContextError) -> CommandPreparationError {
    use SandboxLifecycleCommandError as Lifecycle;
    let observed = match error {
        AgentContextError::Forbidden | AgentContextError::Lifecycle(Lifecycle::Forbidden) => {
            ContextFailure::Forbidden
        }
        AgentContextError::NotReady | AgentContextError::Lifecycle(Lifecycle::NotFound) => {
            ContextFailure::AgentUnavailable
        }
        AgentContextError::Lifecycle(Lifecycle::CredentialSetupRequired) => {
            ContextFailure::CredentialSetupRequired
        }
        AgentContextError::Lifecycle(Lifecycle::ConnectionsRequired { .. }) => {
            ContextFailure::ConnectionsRequired
        }
        AgentContextError::Lifecycle(Lifecycle::Corrupt(_)) => ContextFailure::Corrupt,
        AgentContextError::Lifecycle(Lifecycle::Budget(reason)) => ContextFailure::Budget(reason),
        AgentContextError::Lifecycle(
            Lifecycle::SandboxBusy { .. }
            | Lifecycle::SandboxNotActive { .. }
            | Lifecycle::SandboxNotPaused { .. },
        ) => ContextFailure::ChangingLifecycle,
        _ => ContextFailure::DependencyUnavailable,
    };
    let plan = match context_failure(observed) {
        PreparationFailure::Rejected(reason) => {
            PreparationFailure::Rejected(project_command_refusal(reason))
        }
        PreparationFailure::StateChanged => PreparationFailure::StateChanged,
        PreparationFailure::AuthorityUnavailable => PreparationFailure::AuthorityUnavailable,
        PreparationFailure::DependencyUnavailable => PreparationFailure::DependencyUnavailable,
    };
    project_preparation_failure(plan)
}

fn project_preparation_failure(
    plan: PreparationFailure<CommandFailureCode>,
) -> CommandPreparationError {
    match plan {
        PreparationFailure::Rejected(code) => CommandPreparationError::Rejected(code),
        PreparationFailure::StateChanged => CommandPreparationError::StateChanged,
        PreparationFailure::AuthorityUnavailable => CommandPreparationError::AuthorityUnavailable,
        PreparationFailure::DependencyUnavailable => CommandPreparationError::DependencyUnavailable,
    }
}
