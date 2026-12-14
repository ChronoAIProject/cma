//! Durable command driving. A runtime result never proves absence of an atomic
//! dispatch binding; only the authoritative ledger can decide the next action.

use super::*;
use crate::sandbox::store::{Page, PageRequest};
use crate::{ids::AgentCommandId, now_rfc3339, rfc3339_at};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

#[path = "worker_ownership.rs"]
mod ownership;

#[path = "worker_pacing.rs"]
mod pacing;

#[path = "worker_renew.rs"]
mod renew;

use pacing::{
    api_message_recheck_delay, bounded, is_channel_message, prepare_recheck_delay,
    scope_recheck_delay, unclaimed_cooldown, unclaimed_recheck_delay,
};

pub(super) const IO_BOUND: Duration = Duration::from_secs(15);
const ATTEMPT_BOUND: Duration = Duration::from_secs(45);
pub(super) const LEASE_LIFETIME: Duration = Duration::from_secs(30);
pub(super) const UNCLAIMED_RECHECK_DELAY: Duration = Duration::from_secs(15);
const CONTROL_RETRY_DELAY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAttempt {
    Finished,
    Retry,
    RetryAttachment,
    Reject(CommandFailureCode),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandReadiness {
    Ready,
    NeedsPreparation,
    Retry,
    WaitingForActiveTurn,
    WaitingForAttachment,
    Reject(CommandFailureCode),
}

/// Preparation failures retain their retry/terminal distinction across adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CommandPreparationError {
    #[error("revival authority is temporarily unavailable")]
    AuthorityUnavailable,
    #[error("command or lifecycle state changed; recheck current authority")]
    StateChanged,
    #[error("revival dependency is temporarily unavailable")]
    DependencyUnavailable,
    #[error("command preparation exceeded its IO bound")]
    TimedOut,
    #[error("command preparation refused: {0:?}")]
    Rejected(CommandFailureCode),
}

/// Production implements this with actual current credential authorization and
/// the existing context/claimed-operation services. No actor is synthesized from
/// the envelope owner. Preparation may request revival but may never send input.
#[async_trait::async_trait]
pub trait AgentCommandExecution: Send + Sync {
    /// Fresh authority and target checks, with no lifecycle or runtime effects.
    async fn check_queued(&self, command: &AdmittedAgentCommand) -> CommandReadiness;
    async fn check_queued_with_authority(
        &self,
        command: &AdmittedAgentCommand,
    ) -> (CommandReadiness, Option<CommandExecutionAuthorization>) {
        (self.check_queued(command).await, None)
    }
    async fn prepare_queued(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<(), CommandPreparationError>;
    async fn execute(&self, command: &AdmittedAgentCommand) -> CommandAttempt;
    async fn execute_with_authority(
        &self,
        command: &AdmittedAgentCommand,
        _authority: Option<CommandExecutionAuthorization>,
    ) -> CommandAttempt {
        self.execute(command).await
    }
}

#[derive(Clone)]
pub struct AgentCommandWorker {
    pub(super) store: Arc<dyn AgentCommandWorkerStore>,
    pub(super) dispatched_recheck_delay: Duration,
    execution: Arc<dyn AgentCommandExecution>,
    ownership: Option<Arc<crate::agent_ownership::OwnershipCoordinator>>,
    holder: String,
    ownership_wait_logs: moka::sync::Cache<(AgentCommandId, &'static str), ()>,
    pub(super) model_funding: Option<Arc<crate::sandbox::model_credit::AgentTurnFunding>>,
}

impl AgentCommandWorker {
    pub fn new(
        store: Arc<dyn AgentCommandWorkerStore>,
        execution: Arc<dyn AgentCommandExecution>,
        holder: String,
    ) -> Result<Arc<Self>, CommandLedgerError> {
        Self::with_recheck_delay(store, execution, holder, Duration::ZERO)
    }

    pub fn with_recheck_delay(
        store: Arc<dyn AgentCommandWorkerStore>,
        execution: Arc<dyn AgentCommandExecution>,
        holder: String,
        dispatched_recheck_delay: Duration,
    ) -> Result<Arc<Self>, CommandLedgerError> {
        CommandClaimRequest {
            agent_id: crate::AgentId("validation".into()),
            holder: holder.clone(),
            now: now_rfc3339(),
            expires_at: rfc3339_at(SystemTime::now() + LEASE_LIFETIME),
        }
        .validate()?;
        Ok(Arc::new(Self {
            store,
            execution,
            ownership: None,
            ownership_wait_logs: moka::sync::Cache::builder()
                .max_capacity(4096)
                .time_to_live(Duration::from_secs(60))
                .build(),
            holder,
            dispatched_recheck_delay,
            model_funding: None,
        }))
    }

    pub fn with_model_funding(
        &self,
        funding: Option<Arc<crate::sandbox::model_credit::AgentTurnFunding>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            model_funding: funding,
            ..self.clone()
        })
    }

    pub async fn discover(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
        let result = bounded(self.store.command_work_page(page)).await?;
        // Defend the driver against oversized or nonadvancing adapter pages.
        let checked = finish_command_work_page(result.items.clone(), page)?;
        // Discovery may skip unreadable rows. Its cursor is the last scanned
        // identity and must advance even when no decoded command is returned.
        if result.next.as_ref().is_some_and(|next| {
            next.is_empty()
                || page
                    .cursor
                    .as_ref()
                    .is_some_and(|previous| next <= previous)
                || result
                    .items
                    .last()
                    .is_some_and(|last| next.as_str() < last.receipt.envelope.command_id.as_str())
        }) || checked.next.is_some()
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(result)
    }

    pub async fn run_one(&self, id: &AgentCommandId) -> Result<(), CommandLedgerError> {
        let delay = self.run_scheduled(id).await?;
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        Ok(())
    }

    /// Drive one attempt without occupying a scheduler slot during retry pacing.
    /// The returned cooldown carries no lease or saved authorization; a later
    /// attempt must reread and reauthorize the durable command.
    pub async fn run_scheduled(&self, id: &AgentCommandId) -> Result<Duration, CommandLedgerError> {
        let Some(candidate) = bounded(self.store.get_command(id)).await? else {
            // An unconfirmed admission may still be visible in funding discovery.
            let delay = self
                .model_funding
                .as_ref()
                .map_or(Duration::ZERO, |_| UNCLAIMED_RECHECK_DELAY);
            return Ok(delay);
        };
        candidate.validate()?;
        if &candidate.receipt.envelope.command_id != id {
            return Err(CommandLedgerError::Corrupt);
        }
        let funding_delay = self.reconcile_funding(&candidate).await;
        if candidate.status.is_terminal() {
            return Ok(funding_delay);
        }
        if candidate.work.dispatch.is_some() {
            return self
                .reconcile_dispatched(id, &candidate)
                .await
                .map(|delay| delay.max(funding_delay));
        }
        let delay = candidate.continuation_retry_delay(&now_rfc3339());
        if !delay.is_zero() && !candidate.queue_expired(&now_rfc3339()) {
            return Ok(delay);
        }
        if !candidate.awaiting_claim(&now_rfc3339()) {
            return Ok(Duration::ZERO);
        }
        let checked_at = tokio::time::Instant::now();
        let mut readiness_timed_out = false;
        let (readiness, authority) = if candidate.queue_expired(&now_rfc3339()) {
            (
                CommandReadiness::Reject(CommandFailureCode::QueueTimeout),
                None,
            )
        } else {
            tokio::time::timeout(
                IO_BOUND,
                self.execution.check_queued_with_authority(&candidate),
            )
            .await
            .unwrap_or_else(|_| {
                readiness_timed_out = true;
                (CommandReadiness::Retry, None)
            })
        };
        if !matches!(
            readiness,
            CommandReadiness::Ready | CommandReadiness::NeedsPreparation
        ) {
            tracing::warn!(
                event = "command_readiness",
                command_id = %id,
                agent_id = %candidate.receipt.envelope.agent_id,
                outcome = ?readiness,
                timed_out = readiness_timed_out,
                "Queued command is not ready"
            );
        }
        match readiness {
            CommandReadiness::Ready | CommandReadiness::NeedsPreparation => {}
            CommandReadiness::WaitingForActiveTurn | CommandReadiness::WaitingForAttachment => {
                let delay = prepare_recheck_delay(&candidate);
                return Ok(unclaimed_cooldown(&candidate, delay));
            }
            CommandReadiness::Retry => {
                let delay = unclaimed_recheck_delay(&candidate);
                if is_channel_message(&candidate) {
                    tracing::info!(
                        event = "channel_operation",
                        operation = "command_readiness",
                        stage = "check_queued",
                        outcome = "retry",
                        timed_out = readiness_timed_out,
                        elapsed_ms = checked_at.elapsed().as_millis() as u64,
                        retry_delay_ms = delay.as_millis() as u64,
                        "Channel readiness will be checked again"
                    );
                }
                return Ok(unclaimed_cooldown(&candidate, delay));
            }
            CommandReadiness::Reject(code) => {
                return self.reject_without_dispatch(id, &candidate, code).await;
            }
        }
        let Some(scope) = self.scope(&candidate, true).await else {
            return Ok(unclaimed_cooldown(
                &candidate,
                scope_recheck_delay(&candidate),
            ));
        };
        if readiness == CommandReadiness::NeedsPreparation {
            return scope.run(self.prepare_unclaimed(id, candidate)).await;
        }
        if let Some(delay) = scope.prompt_cooldown(&candidate) {
            return Ok(delay);
        }
        scope
            .run(self.claim_and_drive(id, candidate, authority))
            .await
    }

    // Preparation, native execution and settlement share this attempt's
    // captured epoch. A successor only reconciles separately read durable evidence.
    async fn claim_and_drive(
        &self,
        id: &AgentCommandId,
        candidate: AdmittedAgentCommand,
        authority: Option<CommandExecutionAuthorization>,
    ) -> Result<Duration, CommandLedgerError> {
        let claim_started_at = tokio::time::Instant::now();
        let now = SystemTime::now();
        let selected = bounded(self.store.claim_observed_command(
            CommandClaimRequest {
                agent_id: candidate.receipt.envelope.agent_id.clone(),
                holder: self.holder.clone(),
                now: rfc3339_at(now),
                expires_at: rfc3339_at(now + LEASE_LIFETIME),
            },
            id,
            candidate.revision,
        ))
        .await?;
        let Some(command) = selected else {
            // No short lane lease is held while a paused context is revived.
            // Cancellation leaves any admitted lifecycle work durable.
            let current = bounded(self.store.get_command(id))
                .await?
                .ok_or(CommandLedgerError::NotFound)?;
            current.validate()?;
            if current != candidate {
                return Ok(Duration::ZERO);
            }
            // Interrupt needs no revival. If normal preparation pacing would
            // reach expiry, revisit the lane while its original Turn is eligible.
            if matches!(current.receipt.envelope.command, AgentCommand::Interrupt)
                && current.queue_expired(&rfc3339_at(SystemTime::now() + UNCLAIMED_RECHECK_DELAY))
            {
                return Ok(unclaimed_cooldown(&current, CONTROL_RETRY_DELAY));
            }
            return self.prepare_unclaimed(id, current).await;
        };
        command.validate()?;
        let claim = command
            .work
            .lease
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?
            .claim
            .clone();
        command.require_claim(&claim, &now_rfc3339())?;
        if claim.holder != self.holder
            || claim.agent_id != candidate.receipt.envelope.agent_id
            || command.receipt != candidate.receipt
            || command.key_sha256 != candidate.key_sha256
            || command.target_turn != candidate.target_turn
            || command.revision
                != candidate
                    .revision
                    .checked_add(1)
                    .ok_or(CommandLedgerError::Corrupt)?
            || command.work.dispatch.is_some()
        {
            return Err(CommandLedgerError::Corrupt);
        }
        if command.queue_expired(&now_rfc3339()) {
            return self
                .settle(
                    &command,
                    &claim,
                    CommandAttempt::Reject(CommandFailureCode::QueueTimeout),
                )
                .await;
        }
        let attempt = self
            .drive(&command, &claim, claim_started_at, authority)
            .await;
        self.settle(&command, &claim, attempt).await
    }

    async fn prepare_unclaimed(
        &self,
        id: &AgentCommandId,
        current: AdmittedAgentCommand,
    ) -> Result<Duration, CommandLedgerError> {
        let now = now_rfc3339();
        if !current.awaiting_claim(&now) || current.queue_expired(&now) {
            return Ok(Duration::ZERO);
        }
        let preparation = tokio::time::timeout(IO_BOUND, self.execution.prepare_queued(&current))
            .await
            .unwrap_or(Err(CommandPreparationError::TimedOut));
        if let Err(error) = preparation {
            tracing::warn!(event = "command_preparation", command_id = %id,
                agent_id = %current.receipt.envelope.agent_id,
                boundary = "prepare_queued", error_kind = ?error,
                "Queued command preparation failed");
            if let CommandPreparationError::Rejected(code) = error {
                // The revision CAS refuses stale rejection after another
                // worker claims, dispatches, edits or cancels this command.
                return bounded(self.store.reject_unclaimed_command(
                    id,
                    current.revision,
                    code,
                    now_rfc3339(),
                ))
                .await
                .map(|()| Duration::ZERO);
            }
        }
        // Channel preparation or an explicit interruption may have just
        // cancelled the active turn. Revisit its replacement promptly,
        // still reacquiring authority and the lane on the next attempt.
        Ok(unclaimed_cooldown(
            &current,
            prepare_recheck_delay(&current),
        ))
    }

    async fn drive(
        &self,
        command: &AdmittedAgentCommand,
        claim: &CommandClaim,
        claim_started_at: tokio::time::Instant,
        authority: Option<CommandExecutionAuthorization>,
    ) -> CommandAttempt {
        if tokio::time::Instant::now() >= renew::abort_deadline(claim_started_at) {
            renew::log_abort_before_execute(claim);
            return CommandAttempt::Retry;
        }
        let renew = Box::pin(renew::maintain_claim_lease(
            self.store.as_ref(),
            claim,
            claim_started_at,
        ));
        tokio::select! {
            biased;
            () = renew => CommandAttempt::Retry,
            result = tokio::time::timeout(ATTEMPT_BOUND, self.execution.execute_with_authority(command, authority)) => result.unwrap_or(CommandAttempt::Retry),
        }
    }

    async fn settle(
        &self,
        original: &AdmittedAgentCommand,
        claim: &CommandClaim,
        attempt: CommandAttempt,
    ) -> Result<Duration, CommandLedgerError> {
        // A timeout/failed response may follow a committed binding. Never infer
        // that execution did not occur, and never release/reject from a stale copy.
        let current = bounded(self.store.get_command(&claim.command_id))
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        current.validate()?;
        if current.receipt != original.receipt
            || current.key_sha256 != original.key_sha256
            || current.target_turn != original.target_turn
        {
            return Err(CommandLedgerError::Corrupt);
        }
        if current.status.is_terminal() {
            return Ok(Duration::ZERO);
        }
        if current.work.dispatch.is_some() {
            return bounded(self.store.reconcile_command(&claim.command_id))
                .await
                .map(|_| Duration::ZERO);
        }
        let now = now_rfc3339();
        current.require_claim(claim, &now)?;
        match attempt {
            CommandAttempt::Finished => Err(CommandLedgerError::Corrupt),
            CommandAttempt::Retry | CommandAttempt::RetryAttachment
                if current.queue_expired(&now) =>
            {
                bounded(
                    self.store
                        .reject_command(claim, CommandFailureCode::QueueTimeout, now),
                )
                .await
                .map(|_| Duration::ZERO)
            }
            CommandAttempt::Retry | CommandAttempt::RetryAttachment => {
                bounded(self.store.release_command_claim(claim, now.clone())).await?;
                // Only a confirmed release of an unbound command can yield this
                // cooldown. Ordinary appends use interactive pacing; controls
                // use a short bounded delay to avoid spinning while reattaching.
                let delay = if attempt == CommandAttempt::RetryAttachment {
                    if current.receipt.envelope.is_ordinary_append() {
                        api_message_recheck_delay(
                            &current.receipt.envelope,
                            &current.receipt.admitted_at,
                            &current.queue_deadline,
                            &now,
                        )
                    } else {
                        CONTROL_RETRY_DELAY
                    }
                } else {
                    Duration::ZERO
                };
                Ok(unclaimed_cooldown(&current, delay))
            }
            CommandAttempt::Reject(code) => bounded(self.store.reject_command(claim, code, now))
                .await
                .map(|_| Duration::ZERO),
        }
    }
}

#[cfg(test)]
#[path = "worker_pacing_tests.rs"]
mod pacing_tests;
