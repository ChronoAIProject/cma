use layer2_core::now_rfc3339;
use layer2_core::sandbox::agent_io::*;
use layer2_core::sandbox::{AgentContextError, SandboxLifecycleCommandError};

use super::execution::{
    authority_readiness, authorization_error_kind, check_lineage_target, ResourceCommandExecution,
};

impl ResourceCommandExecution {
    pub(super) async fn prepare(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError> {
        use CommandPreparationError as Error;
        if matches!(command.receipt.envelope.actor, AgentActor::Channel { .. }) {
            return Err(Error::Rejected(CommandFailureCode::AuthorityRevoked));
        }
        if super::trigger_execution::is_first_message(command)
            || !matches!(
                command.receipt.envelope.command,
                AgentCommand::Message { .. }
            )
        {
            return Ok(());
        }
        // Startup already ran under its Create and released this exact command.
        if command.receipt.envelope.has_startup_command_authority() {
            self.checked(command).await.map_err(readiness_error)?;
            return Ok(());
        }
        command
            .validate()
            .map_err(|_| Error::Rejected(CommandFailureCode::ExecutionFailed))?;
        let now = now_rfc3339();
        if !command.awaiting_claim(&now) || command.queue_expired(&now) {
            return Err(Error::StateChanged);
        }
        // Revival authorization already verifies retained custody and Agent/Sandbox
        // access; commit fences the exact durable command row in Mongo.
        let authority = observe_command_preparation(
            command,
            "revival_authorization",
            self.authority
                .authorize_command_revival(&self.access, command),
            authorization_error_kind,
        )
        .await
        .map_err(|error| readiness_error(authority_readiness(error)))?;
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
        let snapshot = authority
            .current_snapshot()
            .await
            .map_err(|error| readiness_error(authority_readiness(error.into())))?;
        let agent = snapshot.lineage.agent.ok_or(Error::AuthorityUnavailable)?;
        check_lineage_target(&agent, &snapshot.lineage.sandbox, command, false)
            .map_err(readiness_error)?;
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
