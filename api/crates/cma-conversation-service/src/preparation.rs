use layer2_core::now_rfc3339;
use layer2_core::sandbox::agent_io::*;
use layer2_core::sandbox::{AgentContextError, SandboxLifecycleCommandError};

use super::execution::{authority_readiness, authorization_error_kind, ResourceCommandExecution};
use crate::readiness::{preparation_route, PreparationRoute};

impl ResourceCommandExecution {
    // formal: open — Project the command envelope and await the selected current-authority or revival check. | readiness::preparation_route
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
        command
            .validate()
            .map_err(|_| Error::Rejected(CommandFailureCode::ExecutionFailed))?;
        let now = now_rfc3339();
        if !command.awaiting_claim(&now) || command.queue_expired(&now) {
            return Err(Error::StateChanged);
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

    pub(super) async fn prepare_revival(
        &self,
        authority: std::sync::Arc<CommandRevivalAuthorization>,
    ) -> Result<(), CommandPreparationError> {
        use CommandPreparationError as Error;
        let command = authority.command();
        if command.receipt.envelope.continuation.is_some() {
            let source = self
                .source_guard
                .as_ref()
                .ok_or(Error::Rejected(CommandFailureCode::AuthorityRevoked))?;
            source
                .check(&command.receipt.envelope)
                .await
                .map_err(|error| match error {
                    CommandAuthorizationError::Revoked => {
                        Error::Rejected(CommandFailureCode::AgentUnavailable)
                    }
                    CommandAuthorizationError::Unavailable
                    | CommandAuthorizationError::RenewalRequired => Error::AuthorityUnavailable,
                })?;
        }
        self.context
            .prepare_command_input(authority)
            .await
            .map_err(context_error)
    }
}

fn readiness_error(readiness: CommandReadiness) -> CommandPreparationError {
    match readiness {
        CommandReadiness::Reject(code) => CommandPreparationError::Rejected(code),
        CommandReadiness::WaitingForActiveTurn | CommandReadiness::WaitingForAttachment => {
            CommandPreparationError::StateChanged
        }
        _ => CommandPreparationError::AuthorityUnavailable,
    }
}

fn context_error(error: AgentContextError) -> CommandPreparationError {
    use CommandFailureCode as Failure;
    use CommandPreparationError as Error;
    use SandboxLifecycleCommandError as Lifecycle;
    match error {
        AgentContextError::Forbidden | AgentContextError::Lifecycle(Lifecycle::Forbidden) => {
            Error::Rejected(Failure::AuthorityRevoked)
        }
        AgentContextError::NotReady | AgentContextError::Lifecycle(Lifecycle::NotFound) => {
            Error::Rejected(Failure::AgentUnavailable)
        }
        AgentContextError::Lifecycle(Lifecycle::CredentialSetupRequired) => {
            Error::Rejected(Failure::CredentialSetupRequired)
        }
        AgentContextError::Lifecycle(Lifecycle::ConnectionsRequired { .. }) => {
            Error::Rejected(Failure::ConnectionsRequired)
        }
        AgentContextError::Lifecycle(Lifecycle::Corrupt(_)) => {
            Error::Rejected(Failure::ExecutionFailed)
        }
        AgentContextError::Lifecycle(Lifecycle::Budget(reason)) => {
            Error::Rejected(Failure::from_budget(reason))
        }
        AgentContextError::Lifecycle(
            Lifecycle::SandboxBusy { .. }
            | Lifecycle::SandboxNotActive { .. }
            | Lifecycle::SandboxNotPaused { .. },
        ) => Error::StateChanged,
        _ => Error::DependencyUnavailable,
    }
}
