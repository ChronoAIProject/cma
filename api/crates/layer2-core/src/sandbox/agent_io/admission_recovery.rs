use super::*;

#[cfg(test)]
#[path = "admission_recovery_tests.rs"]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RefreshDecision {
    Retry,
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
    pub(super) fn prepare_refresh(
        expected: &CommandReservation,
        refresh: RevisionRefresh,
        previous: &AuthorizedResource,
        fresh_authorized: &AuthorizedResource,
        fresh: &mut CommandReservation,
        retry_deadline: tokio::time::Instant,
    ) -> Result<RefreshDecision, CommandAdmissionError> {
        let same_scope =
            fresh.scope() == expected.scope() && fresh.envelope.owner == expected.envelope.owner;
        if !same_scope
            || fresh.envelope.authorization != expected.envelope.authorization
            || fresh.policy != expected.policy
            || !refresh.matches(previous, fresh_authorized, fresh)
        {
            return Ok(if same_scope && fresh.binding.is_none() {
                RefreshDecision::RecoverTerminal
            } else {
                RefreshDecision::Conflict
            });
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

    /// A reservation conflict can precede the store's key check.
    /// A terminal receipt can be recovered without joining live work.
    pub(super) async fn recover_terminal_on_conflict(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        expected: &CommandReservation,
        retry_deadline: tokio::time::Instant,
        result: Result<CommandReservationResult, CommandLedgerError>,
    ) -> Result<Result<CommandReservationResult, CommandLedgerError>, CommandAdmissionError> {
        if !matches!(
            result,
            Err(CommandLedgerError::Conflict | CommandLedgerError::KnownAborted)
        ) {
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
            Ok(Some(record)) if record.status.is_terminal() => {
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
