use super::*;
use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_acquisition, turn_ownership, AcquisitionReply, AcquisitionStep, OwnershipCheck, OwnershipStep,
};
use crate::agent_ownership::{
    receiver_diagnostics::capture_acquisition_refusal, Authority, OwnershipCoordinator,
    OwnershipError,
};
use std::future::Future;

pub(super) enum WriteScope {
    Ledger,
    Owned(Arc<Authority>),
}

impl WriteScope {
    // Avoid taking and releasing the same claim while a heartbeat is due.
    // formal: blocked — Recheck the current owner's prompt window only for messages. | Live owner and monotonic clock | turn_ownership selects the heartbeat cooldown. | sandbox::agent_io::worker::pacing_tests::short_lease_defers_plain_and_interrupt_successors_without_refreshing_deadlines
    pub(super) fn prompt_cooldown(&self, candidate: &AdmittedAgentCommand) -> Option<Duration> {
        let owned = matches!(self, Self::Owned(_));
        let message = matches!(candidate.receipt.envelope.command, AgentCommand::Message { .. });
        let check = OwnershipCheck::Prompt { owned, message, can_start: None };
        if turn_ownership(check) != OwnershipStep::CheckPrompt {
            return None;
        }
        let Self::Owned(owner) = self else {
            return None;
        };
        let check = OwnershipCheck::Prompt { owned, message, can_start: Some(owner.can_start_prompt()) };
        (turn_ownership(check) == OwnershipStep::Cooldown).then(|| {
            unclaimed_cooldown(
                candidate,
                Duration::from_millis(crate::agent_ownership::HEARTBEAT_INTERVAL_MS),
            )
        })
    }

    pub(super) async fn run<T>(
        self,
        work: impl Future<Output = Result<T, CommandLedgerError>>,
    ) -> Result<T, CommandLedgerError> {
        match self {
            Self::Ledger => work.await,
            Self::Owned(authority) => authority
                .run(work)
                .await
                .map_err(|_| CommandLedgerError::StaleClaim)?,
        }
    }
}

impl AgentCommandWorker {
    // formal: blocked — Reconcile a previously bound command and retry a stale continuation under the current owner. | Async ledger and ownership | turn_ownership selects retry, owner wait and terminal pacing. The stale_continuation_reconciles_again_only_with_owner_custody case checks the retry token. | sandbox::agent_io::worker::renew::renew_tests::foreign_owner_waits_on_reconciliation_and_first_message_refusal
    pub(super) async fn reconcile_dispatched(
        &self,
        id: &AgentCommandId,
        command: &AdmittedAgentCommand,
    ) -> Result<Duration, CommandLedgerError> {
        let mut result = bounded(self.store.reconcile_command(id)).await;
        let retry = OwnershipCheck::Reconcile {
            stale: matches!(result, Err(CommandLedgerError::StaleClaim)),
            configured: self.ownership.is_some(),
            continuation: command.receipt.envelope.continuation.is_some(),
        };
        if turn_ownership(retry) == OwnershipStep::RetryOwned {
            let scope = self.scope(command, true).await;
            if turn_ownership(OwnershipCheck::Refusal { available: scope.is_some() }) == OwnershipStep::Wait {
                return Ok(UNCLAIMED_RECHECK_DELAY);
            }
            let scope = scope.ok_or(CommandLedgerError::StaleClaim)?;
            result = scope.run(bounded(self.store.reconcile_command(id))).await;
        }
        let readback = OwnershipCheck::Readback {
            missing: matches!(result, Err(CommandLedgerError::NotFound)),
            terminal: result.as_ref().is_ok_and(|command| command.status.is_terminal()),
        };
        if turn_ownership(readback) == OwnershipStep::Stop {
            return Ok(Duration::ZERO);
        }
        let reconciled = result?;
        Ok(super::reconcile_pacing::recheck_delay(
            reconciled.status,
            self.dispatched_recheck_delay,
        ))
    }

    // formal: blocked — Refuse the original command only with its required scope. | Async ownership and guarded ledger write | turn_ownership selects the wait or revision-fenced refusal. | sandbox::agent_io::worker::renew::renew_tests::foreign_owner_waits_on_reconciliation_and_first_message_refusal
    pub(super) async fn reject_without_dispatch(
        &self,
        id: &AgentCommandId,
        command: &AdmittedAgentCommand,
        code: CommandFailureCode,
    ) -> Result<Duration, CommandLedgerError> {
        let writes_agent = command.receipt.envelope.is_first_message();
        let scope = self.scope(command, writes_agent).await;
        if turn_ownership(OwnershipCheck::Refusal { available: scope.is_some() }) == OwnershipStep::Wait {
            return Ok(UNCLAIMED_RECHECK_DELAY);
        }
        let scope = scope.ok_or(CommandLedgerError::StaleClaim)?;
        scope
            .run(async {
                bounded(self.store.reject_unclaimed_command(
                    id,
                    command.revision,
                    code,
                    now_rfc3339(),
                ))
                .await
                .map(|()| Duration::ZERO)
            })
            .await
    }

    pub fn with_ownership(&self, ownership: Option<Arc<OwnershipCoordinator>>) -> Arc<Self> {
        Arc::new(Self {
            ownership,
            ..self.clone()
        })
    }

    // formal: blocked — Obtain custody only when the write needs the Agent. | Ownership coordinator and diagnostic receipt | turn_ownership selects the ledger or acquisition, and turn_acquisition retains the observed diagnostic. | sandbox::agent_operation_tests::command_driver_tests::peer_without_agent_ownership_leaves_queued_command_for_the_owner
    pub(super) async fn scope(
        &self,
        command: &AdmittedAgentCommand,
        needs_agent: bool,
    ) -> Option<WriteScope> {
        let check = OwnershipCheck::Scope { configured: self.ownership.is_some(), needs_agent };
        if turn_ownership(check) == OwnershipStep::Ledger {
            return Some(WriteScope::Ledger);
        }
        let ownership = self.ownership.as_ref()?;
        let envelope = &command.receipt.envelope;
        let (result, refusal) = capture_acquisition_refusal(tokio::time::timeout(
            IO_BOUND,
            ownership.acquire(&envelope.agent_id),
        ))
        .await;
        let reply = match &result {
            Ok(Ok(Some(_))) => AcquisitionReply::Granted,
            Err(_) => AcquisitionReply::TimedOut,
            Ok(Ok(None)) => AcquisitionReply::Missing,
            Ok(Err(error)) => match error {
                OwnershipError::Stale => AcquisitionReply::Stale,
                OwnershipError::IncompatibleProtocol => AcquisitionReply::Incompatible,
                OwnershipError::Invalid(_) => AcquisitionReply::Invalid,
                OwnershipError::Unavailable(_) => AcquisitionReply::Unavailable,
            },
        };
        match turn_acquisition(reply, refusal) {
            AcquisitionStep::Owned => result.ok()?.ok()?.map(WriteScope::Owned),
            AcquisitionStep::Wait(reason) => {
                self.record_wait(command, reason);
                None
            }
        }
    }

    pub(super) fn record_wait(&self, command: &AdmittedAgentCommand, reason: &'static str) {
        let envelope = &command.receipt.envelope;
        self.ownership_wait_logs
            .get_with((envelope.command_id.clone(), reason), || {
                tracing::info!(event = "command_ownership_wait", command_id = %envelope.command_id,
                agent_id = %envelope.agent_id, reason, "Queued command is awaiting dispatch");
            });
    }
}
