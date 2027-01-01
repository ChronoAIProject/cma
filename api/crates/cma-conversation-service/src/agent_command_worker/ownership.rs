use super::*;
use layer2_core::agent_ownership::{
    receiver_diagnostics::capture_acquisition_refusal, Authority, OwnershipError,
};
use run_rules::{owner_needed, prompt_waits, reconcile_again};
use std::future::Future;

pub(super) enum WriteScope {
    Ledger,
    Owned(Arc<Authority>),
}

impl WriteScope {
    // Avoid taking and releasing the same claim while a heartbeat is due.
    pub(super) fn prompt_cooldown(&self, candidate: &AdmittedAgentCommand) -> Option<Duration> {
        let message = matches!(
            candidate.receipt.envelope.command,
            AgentCommand::Message { .. }
        );
        let can_start = match self {
            Self::Ledger => None,
            Self::Owned(owner) => Some(owner.can_start_prompt()),
        };
        prompt_waits(message, can_start).then(|| {
            unclaimed_cooldown(
                candidate,
                Duration::from_millis(layer2_core::agent_ownership::HEARTBEAT_INTERVAL_MS),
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
    pub(super) async fn reconcile_dispatched(
        &self,
        id: &AgentCommandId,
        command: &AdmittedAgentCommand,
    ) -> Result<Duration, CommandLedgerError> {
        let mut result = bounded(self.store.reconcile_command(id)).await;
        if reconcile_again(
            matches!(result, Err(CommandLedgerError::StaleClaim)),
            self.ownership.is_some(),
            command.receipt.envelope.continuation.is_some(),
        ) {
            let Some(scope) = self.scope(command, true).await else {
                return Ok(UNCLAIMED_RECHECK_DELAY);
            };
            result = scope.run(bounded(self.store.reconcile_command(id))).await;
        }
        let reconciled = match result {
            Err(CommandLedgerError::NotFound) => return Ok(Duration::ZERO),
            result => result?,
        };
        Ok(pacing::recheck_delay(
            reconciled.status,
            self.dispatched_recheck_delay,
        ))
    }

    pub(super) async fn reject_without_dispatch(
        &self,
        id: &AgentCommandId,
        command: &AdmittedAgentCommand,
        code: CommandFailureCode,
    ) -> Result<Duration, CommandLedgerError> {
        let writes_agent = command.receipt.envelope.is_first_message();
        let Some(scope) = self.scope(command, writes_agent).await else {
            return Ok(UNCLAIMED_RECHECK_DELAY);
        };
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

    pub(super) async fn scope(
        &self,
        command: &AdmittedAgentCommand,
        needs_agent: bool,
    ) -> Option<WriteScope> {
        let owned = self.ownership.is_some();
        let owner = self.ownership.as_ref();
        let Some(ownership) = owner.filter(|_| owner_needed(owned, needs_agent)) else {
            return Some(WriteScope::Ledger);
        };
        let envelope = &command.receipt.envelope;
        let (result, refusal) = capture_acquisition_refusal(tokio::time::timeout(
            IO_BOUND,
            ownership.acquire(&envelope.agent_id),
        ))
        .await;
        let reason = match result {
            Ok(Ok(Some(authority))) => return Some(WriteScope::Owned(authority)),
            Err(_) => "ownership_timeout",
            Ok(Ok(None)) => refusal.unwrap_or("no_local_owner"),
            Ok(Err(error)) => refusal.unwrap_or(match error {
                OwnershipError::Stale => "stale_authority",
                OwnershipError::IncompatibleProtocol => "incompatible_protocol",
                OwnershipError::Invalid(_) => "invalid_ownership_record",
                OwnershipError::Unavailable(_) => "ownership_unavailable",
            }),
        };
        self.record_wait(command, reason);
        None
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
