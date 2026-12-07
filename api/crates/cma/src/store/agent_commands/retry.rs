//! Give competing command admissions time to commit without extending authority.
use crate::store::transaction_terminal::{GuardedTerminal as _, KillOnDrop};
use layer2_core::sandbox::agent_io::{
    CommandLedgerError, CommandReservation, CommandReservationResult,
};

use super::super::member_write_diagnostics::driver_code;
use super::super::sandbox_mongo::{
    abort_with_acknowledgment, commit_transaction, is_confirmed_body_retry,
    start_read_first_transaction, start_transaction, CommitOutcome, MongoSandboxStore,
};
use super::{reserve, ApplyError};

use std::time::Duration;
use tokio::time::Instant;

pub(super) struct CommandAdmissionRetries {
    deadline: Instant,
    attempt: u32,
}

impl CommandAdmissionRetries {
    pub(super) fn new(authority_deadline: Option<Instant>) -> Self {
        Self::with_deadline(authority_deadline, None)
    }

    pub(super) fn deadline(&self) -> Instant {
        self.deadline
    }

    pub(super) fn with_deadline(
        authority_deadline: Option<Instant>,
        retry_deadline: Option<Instant>,
    ) -> Self {
        let ceiling = Instant::now() + Duration::from_secs(5);
        let budget = retry_deadline.map_or(ceiling, |deadline| deadline.min(ceiling));
        Self {
            deadline: authority_deadline.map_or(budget, |deadline| deadline.min(budget)),
            attempt: 0,
        }
    }

    // Wait only between complete, retryable attempts. Never cancel an active
    // transaction or interrupt ambiguous-commit handling to enforce this budget.
    pub(super) async fn next(&mut self) -> bool {
        let now = Instant::now();
        if now >= self.deadline {
            return false;
        }
        if self.attempt == 0 {
            self.attempt = 1;
            return true;
        }
        let backoff = 5_u64 << (self.attempt - 1).min(4);
        let delay = Duration::from_millis(backoff).min(self.deadline - now);
        tokio::time::sleep(delay).await;
        self.attempt = self.attempt.saturating_add(1);
        Instant::now() < self.deadline
    }
}

pub(super) async fn reserve_command(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    sandbox_fence: Option<u64>,
) -> Result<CommandReservationResult, CommandLedgerError> {
    let mut retries = CommandAdmissionRetries::new(request.authority_deadline);
    let mut transient_abort = false;
    while retries.next().await {
        request.require_current_authority()?;
        let mut session = store
            .client
            .start_session()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let read_first = request.binding.is_none();
        if read_first {
            start_read_first_transaction(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
        } else {
            start_transaction(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
        }
        // Without a separate barrier command, a cancelled first read can still
        // open the server transaction before the driver marks it started.
        let cleanup = read_first.then(|| KillOnDrop::arm(&session));
        let reservation = match sandbox_fence {
            Some(fence) => {
                reserve::apply_at_sandbox_fence(store, request, fence, &mut session).await
            }
            None => reserve::apply(store, request, &mut session).await,
        };
        let result = match reservation {
            Ok(result) => result,
            Err(ApplyError::Domain(error)) => {
                if error == CommandLedgerError::Conflict
                    && request.binding.is_none()
                    && request.envelope.continuation.is_none()
                {
                    let aborted = abort_with_acknowledgment(&mut session).await;
                    if let Some(cleanup) = cleanup {
                        cleanup.disarm();
                    }
                    aborted.map_err(|_| CommandLedgerError::Unavailable)?;
                    tracing::info!(agent_hash = %request.admission_agent_hash(),
                        transaction_disposition = "precommit_abort_acknowledged",
                        "Command admission transaction refused");
                    return Err(CommandLedgerError::KnownAborted);
                }
                let _ = session.abort_guarded().await;
                if let Some(cleanup) = cleanup {
                    cleanup.disarm();
                }
                return Err(error);
            }
            Err(ApplyError::Driver(error)) => {
                let _ = session.abort_guarded().await;
                if let Some(cleanup) = cleanup {
                    cleanup.disarm();
                }
                if is_confirmed_body_retry(&error) {
                    transient_abort = true;
                    tracing::info!(agent_hash = %request.admission_agent_hash(),
                        driver_code = driver_code(&error),
                        transaction_disposition = "body_retry",
                        "Command admission transaction refused");
                    continue;
                }
                return Err(CommandLedgerError::Unavailable);
            }
        };
        if let Err(error) = request.require_current_authority() {
            let _ = session.abort_guarded().await;
            if let Some(cleanup) = cleanup {
                cleanup.disarm();
            }
            return Err(error);
        }
        if let Some(cleanup) = cleanup {
            cleanup.disarm();
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                let (command, disposition) = match &result {
                    CommandReservationResult::Created(command) => (command, "admitted"),
                    CommandReservationResult::Existing(command) => (command, "replay"),
                };
                tracing::debug!(
                    agent_hash = %request.admission_agent_hash(),
                    command_id = %command.receipt.envelope.command_id,
                    response_id = ?command.receipt.response_id,
                    fingerprint = %command.receipt.envelope.request_fingerprint,
                    admitted_at = %command.receipt.admitted_at,
                    command_order = command.receipt.agent_order,
                    disposition,
                    status = ?command.status,
                    "Confirmed command receipt"
                );
                return Ok(result);
            }
            CommitOutcome::Retry(error) => {
                transient_abort = true;
                tracing::info!(agent_hash = %request.admission_agent_hash(),
                    driver_code = driver_code(&error),
                    transaction_disposition = "commit_retry",
                    "Command admission transaction refused");
                continue;
            }
            // Nothing has executed. Never acknowledge an unconfirmed
            // reservation or discard its permanent idempotency identity.
            outcome @ (CommitOutcome::Unknown(_) | CommitOutcome::Failed(_)) => {
                tracing::info!(agent_hash = %request.admission_agent_hash(),
                    transaction_disposition = if matches!(outcome, CommitOutcome::Unknown(_)) {
                        "commit_unknown"
                    } else {
                        "commit_failed"
                    },
                    "Command admission transaction refused");
                return Err(CommandLedgerError::Unavailable);
            }
        }
    }
    Err(
        if transient_abort
            && request.binding.is_none()
            && request.envelope.continuation.is_none()
            && matches!(
                request.envelope.command,
                layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
            )
        {
            CommandLedgerError::Unavailable
        } else {
            CommandLedgerError::Conflict
        },
    )
}
