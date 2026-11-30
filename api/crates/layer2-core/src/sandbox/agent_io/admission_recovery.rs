use super::*;

#[cfg(test)]
#[path = "admission_recovery_tests.rs"]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RefreshDecision {
    Retry,
    RetrySetup,
    ReloadSetup,
    RecoverTerminal,
    Conflict,
}

pub(super) fn can_recover_terminal(
    source: CommandSubmissionSource,
    binding_policy: Option<Option<u64>>,
    expected: &CommandReservation,
) -> bool {
    binding_policy.is_none()
        && expected.binding.is_none()
        && matches!(source, CommandSubmissionSource::Api)
        && matches!(expected.envelope.command, AgentCommand::Message { .. })
}

impl AgentCommandService {
    pub(super) async fn prepare_refresh(
        &self,
        expected: &CommandReservation,
        refresh: RevisionRefresh,
        previous: &AuthorizedResource,
        fresh: (&AuthorizedResource, &mut CommandReservation),
        retry_deadline: tokio::time::Instant,
        allow_setup: bool,
    ) -> Result<RefreshDecision, CommandAdmissionError> {
        let (fresh_authorized, fresh) = fresh;
        let same_scope =
            fresh.scope() == expected.scope() && fresh.envelope.owner == expected.envelope.owner;
        let mut target_mismatches = Vec::new();
        let refusal = if !same_scope {
            Some("scope")
        } else if fresh.envelope.authorization != expected.envelope.authorization {
            Some("authorization")
        } else if fresh.policy != expected.policy {
            Some("policy")
        } else {
            target_mismatches = refresh.target_mismatches(previous, fresh_authorized, fresh);
            (!target_mismatches.is_empty()).then_some("target")
        };
        let mut setup_confirmation_advanced = false;
        let setup_retry = if allow_setup
            && refusal == Some("target")
            && matches!(refresh, RevisionRefresh::Retained)
            && fresh.binding.is_none()
        {
            if let Some((agent, binding, operation)) =
                super::refresh::onboarding_setup_transition(previous, fresh_authorized)
            {
                let command = tokio::time::timeout_at(
                    retry_deadline,
                    self.store
                        .get_operation_command(&agent.id, operation.sequence),
                )
                .await
                .map_err(|_| CommandLedgerError::Unavailable)??;
                command.as_ref().is_some_and(|command| {
                    let matches = super::refresh::onboarding_setup_command_matches(
                        binding, operation, agent, command,
                    );
                    setup_confirmation_advanced = matches
                        && operation.state
                            == crate::sandbox::AgentOperationDelivery::DispatchFenced
                        && command.work.observation.as_ref().is_some_and(|observed| {
                            observed.delivery
                                == crate::sandbox::AgentOperationDelivery::WriteConfirmed
                        });
                    matches
                })
            } else {
                false
            }
        } else {
            false
        };
        let decision = match refusal {
            None => RefreshDecision::Retry,
            Some("target") if setup_confirmation_advanced => RefreshDecision::ReloadSetup,
            Some("target") if setup_retry => RefreshDecision::RetrySetup,
            Some(_) if same_scope && fresh.binding.is_none() => RefreshDecision::RecoverTerminal,
            Some(_) => RefreshDecision::Conflict,
        };
        tracing::info!(
            agent_hash = %expected.admission_agent_hash(),
            reason = refresh.code(),
            ?refusal,
            ?target_mismatches,
            expected_agent_revision = expected.expected_agent_revision,
            observed_agent_revision = fresh.expected_agent_revision,
            expected_sandbox_revision = expected.parent.expected_revision,
            observed_sandbox_revision = fresh.parent.expected_revision,
            refresh = match decision {
                RefreshDecision::Retry => "retry",
                RefreshDecision::RetrySetup => "retry_onboarding_setup",
                RefreshDecision::ReloadSetup => "reload_confirmed_setup",
                RefreshDecision::RecoverTerminal => "lookup",
                RefreshDecision::Conflict => "refused",
            },
            "Command admission refresh evaluated"
        );
        if !matches!(
            decision,
            RefreshDecision::Retry | RefreshDecision::RetrySetup
        ) {
            return Ok(decision);
        }
        fresh.envelope.clone_from(&expected.envelope);
        fresh.key_sha256.clone_from(&expected.key_sha256);
        fresh.response_id = expected.response_id.clone();
        fresh.admitted_at = expected.admitted_at.clone();
        fresh.queue_deadline = expected.queue_deadline.clone();
        // Fresh evidence cannot extend the original authority or IO budget.
        fresh.authority_deadline = Some(
            fresh
                .authority_deadline
                .map_or(retry_deadline, |deadline| deadline.min(retry_deadline)),
        );
        fresh.validate()?;
        Ok(RefreshDecision::Retry)
    }

    /// A reservation conflict may precede the key check. A lost commit reply
    /// may already have an accepted receipt of any status.
    pub(super) async fn recover_terminal_on_conflict(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        expected: &CommandReservation,
        retry_deadline: tokio::time::Instant,
        result: Result<CommandReservationResult, CommandLedgerError>,
    ) -> Result<Result<CommandReservationResult, CommandLedgerError>, CommandAdmissionError> {
        let unavailable = matches!(result, Err(CommandLedgerError::Unavailable));
        if !unavailable
            && !matches!(
                result,
                Err(CommandLedgerError::Conflict | CommandLedgerError::KnownAborted)
            )
        {
            return Ok(result);
        }
        expected.require_current_authority()?;
        let capability = command_capability(&expected.envelope.command);
        let read = match tokio::time::timeout_at(
            retry_deadline,
            self.read_admitted(authorized, target, capability, expected),
        )
        .await
        {
            Ok(outcome) => outcome,
            Err(_) => {
                expected.require_current_authority()?;
                return Ok(result);
            }
        };
        match read {
            Ok(Some(record)) if unavailable || record.status.is_terminal() => {
                expected.require_current_authority()?;
                Ok(Ok(CommandReservationResult::Existing(Box::new(record))))
            }
            Ok(_) | Err(CommandAdmissionError::Ledger(CommandLedgerError::Unavailable)) => {
                Ok(result)
            }
            Err(error) => Err(error),
        }
    }
}
