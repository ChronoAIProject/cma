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
    // formal: core — Say how long a message waits for the next heartbeat of its owner. | Agent ownership clock | Read whether the owner can still start a prompt. | agent_command_worker::run_rules::prompt_waits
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

    // formal: no decision — Run the work under the held authority and report its loss as a stale claim.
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
    // formal: core — Reconcile a dispatched command and say when to look again. | AgentCommandWorkerStore and OwnershipCoordinator | A command that no longer exists needs no recheck. A second attempt runs only under the owner. Also decided by agent_command_worker::run_rules::dispatched_pause. | agent_command_worker::run_rules::reconcile_again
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

    // formal: no decision — Record the refusal of the observed revision under the scope of its command. A command whose owner is not available waits. The first message of an Agent also writes the Agent.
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

    // formal: no decision — Copy the worker with the ownership service.
    pub fn with_ownership(&self, ownership: Option<Arc<OwnershipCoordinator>>) -> Arc<Self> {
        Arc::new(Self {
            ownership,
            ..self.clone()
        })
    }

    // formal: core — Hold the authority for a write, or name why it is not available. | OwnershipCoordinator | A write to the ledger alone needs no owner. The refusal of the coordinator wins over the kind of its error. | agent_command_worker::run_rules::owner_needed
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

    // formal: no decision — Log one reason of one command once a minute.
    pub(super) fn record_wait(&self, command: &AdmittedAgentCommand, reason: &'static str) {
        let envelope = &command.receipt.envelope;
        self.ownership_wait_logs
            .get_with((envelope.command_id.clone(), reason), || {
                tracing::info!(event = "command_ownership_wait", command_id = %envelope.command_id,
                agent_id = %envelope.agent_id, reason, "Queued command is awaiting dispatch");
            });
    }
}
