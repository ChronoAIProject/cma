//! Durable command driving. A runtime result never proves absence of an atomic
//! dispatch binding; only the authoritative ledger can decide the next action.

use super::*;
use crate::agent_ownership::ReconciliationOwner;
use crate::sandbox::store::{Page, PageRequest};
use crate::{ids::AgentCommandId, now_rfc3339, rfc3339_at};
use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_attachment, turn_claim_receipt, turn_claim_window, turn_drive, turn_inline, turn_missed_claim, turn_preparation, turn_settlement,
    AppendWait, AttachmentStep, ClaimReceipt, ClaimWindow, ClaimedTurn, DriveAttempt, DriveObservation, DriveStep, ExpectedClaim, FollowupTarget,
    InlineObservation, InlineStep, MissedClaim, MissedStep, TurnAttempt, TurnClaim, TurnClock,
    PreparationCheck, PreparationStep, TurnReadback, TurnSettlement,
    turn_worker, WorkerCheck, WorkerReadiness, WorkerStep,
};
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
    ) -> (CommandReadiness, Option<QueuedCommandAuthorization>) {
        (self.check_queued(command).await, None)
    }
    async fn prepare_authorized_revival(
        &self,
        proof: Arc<CommandRevivalAuthorization>,
    ) -> Result<(), CommandPreparationError> {
        self.prepare_queued(proof.command()).await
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
    /// The ledger copied the recorded result of this bound command. A check
    /// that reads the ledger can use it from now on.
    // formal: no decision — Do nothing where no check waits for a result.
    fn result_copied(&self, _command: &AdmittedAgentCommand) {}
}

#[derive(Clone)]
pub struct AgentCommandWorker {
    pub(super) store: Arc<dyn AgentCommandWorkerStore>,
    pub(super) dispatched_recheck_delay: Duration,
    execution: Arc<dyn AgentCommandExecution>,
    pub(super) ownership: Option<Arc<crate::agent_ownership::OwnershipCoordinator>>,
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
        Ok(self.discover_with_owners(page).await?.0)
    }

    pub(super) async fn discover_with_owners(
        &self,
        page: &PageRequest,
    ) -> Result<(Page<AdmittedAgentCommand>, Option<Vec<ReconciliationOwner>>), CommandLedgerError>
    {
        let (result, owners) = bounded(self.store.command_work_page_with_owners(page)).await?;
        // Defend the driver against oversized or nonadvancing adapter pages.
        let checked = finish_command_work_page(result.items, page)?;
        // Discovery may skip unreadable rows. Its cursor is the last scanned
        // identity and must advance even when no decoded command is returned.
        if result.next.as_ref().is_some_and(|next| {
            next.is_empty()
                || page
                    .cursor
                    .as_ref()
                    .is_some_and(|previous| next <= previous)
                || checked
                    .items
                    .last()
                    .is_some_and(|last| next.as_str() < last.receipt.envelope.command_id.as_str())
        }) || checked.next.is_some()
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok((
            Page {
                items: checked.items,
                next: result.next,
            },
            owners,
        ))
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
        self.run_with_pickup(id, None).await
    }

    /// A control scan already read the durable row. Only use it for the
    /// immediate attempt, whose claim still checks its revision and owner.
    // formal: blocked — Drive the observed command through ownership and readiness under live custody. | Ledger, funding, wall clock and runtime checks | turn_worker selects the original pickup, refusal, recheck and execution routes. blocked_adoption_skips_new_authorization_but_keeps_the_local_owner_runnable covers the local owner exception. | sandbox::agent_io::worker::renew::renew_tests::settlement::interrupt_pickup_reauthorizes_without_rereading_and_cannot_dispatch_twice
    pub async fn run_with_pickup(
        &self,
        id: &AgentCommandId,
        pending: Option<Box<InterruptPickup>>,
    ) -> Result<Duration, CommandLedgerError> {
        let now = now_rfc3339();
        let pickup = pending.filter(|pickup| {
            let command = &pickup.command;
            let check = WorkerCheck::Pickup {
                interrupt: matches!(command.receipt.envelope.command, AgentCommand::Interrupt),
                status: super::evidence::finish_status(command.status),
                dispatch: command.work.dispatch.is_some(),
                lease: command.work.lease.as_ref()
                    .and_then(|lease| crate::seconds_from_rfc3339(&lease.expires_at)),
                clock: TurnClock {
                    now: crate::seconds_from_rfc3339(&now),
                    deadline: crate::seconds_from_rfc3339(&command.queue_deadline),
                },
            };
            turn_worker::<CommandFailureCode>(check) == WorkerStep::UsePickup
        });
        let (candidate, lane) = match pickup {
            Some(pickup) => (Some(pickup.command), Some(pickup.lane)),
            None => (bounded(self.store.get_command(id)).await?, None),
        };
        let Some(candidate) = candidate else {
            // An unconfirmed admission may still be visible in funding discovery.
            let missing = WorkerCheck::Missing { funding: self.model_funding.is_some() };
            return Ok(match turn_worker::<CommandFailureCode>(missing) {
                WorkerStep::RecheckFunding => UNCLAIMED_RECHECK_DELAY,
                _ => Duration::ZERO,
            });
        };
        candidate.validate()?;
        let identity = WorkerCheck::Identity {
            expected: id.as_str(),
            observed: candidate.receipt.envelope.command_id.as_str(),
        };
        if turn_worker::<CommandFailureCode>(identity) != WorkerStep::Funding {
            return Err(CommandLedgerError::Corrupt);
        }
        let funding_delay = self.reconcile_funding(&candidate).await;
        let retained = WorkerCheck::Retained {
            status: super::evidence::finish_status(candidate.status),
            dispatch: candidate.work.dispatch.is_some(),
        };
        match turn_worker::<CommandFailureCode>(retained) {
            WorkerStep::Terminal => return Ok(funding_delay),
            WorkerStep::Reconcile => {
                return self.reconcile_dispatched(id, &candidate).await
                    .map(|delay| delay.max(funding_delay));
            }
            WorkerStep::CheckDelay => {}
            _ => return Err(CommandLedgerError::Corrupt),
        }
        let delay = candidate.continuation_retry_delay(&now_rfc3339());
        let deferred = WorkerCheck::Deferred {
            delay: delay.as_secs(),
            expired: !delay.is_zero() && candidate.queue_expired(&now_rfc3339()),
        };
        if let WorkerStep::Wait(seconds) = turn_worker::<CommandFailureCode>(deferred) {
            return Ok(Duration::from_secs(seconds));
        }
        let check = WorkerCheck::Awaiting {
            status: super::evidence::finish_status(candidate.status),
            dispatch: candidate.work.dispatch.is_some(),
            lease: candidate.work.lease.as_ref()
                .and_then(|lease| crate::seconds_from_rfc3339(&lease.expires_at)),
            now: crate::seconds_from_rfc3339(&now_rfc3339()),
        };
        if turn_worker::<CommandFailureCode>(check) != WorkerStep::CheckOwner {
            return Ok(Duration::ZERO);
        }
        let envelope = &candidate.receipt.envelope;
        let followup = envelope.is_interactive_followup();
        let interrupt = matches!(envelope.command, AgentCommand::Interrupt);
        let owner = WorkerCheck::Owner {
            followup,
            interrupt,
            expired: (followup || interrupt) && candidate.queue_expired(&now_rfc3339()),
            configured: self.ownership.is_some(),
        };
        if turn_worker::<CommandFailureCode>(owner) == WorkerStep::InspectOwner {
            let owner = self.ownership.as_ref().ok_or(CommandLedgerError::Corrupt)?;
            let ready = owner.is_ready();
            let adoption = WorkerCheck::Adoption {
                ready,
                deferred: ready && owner.new_acquisition_deferred(&envelope.agent_id),
            };
            if turn_worker::<CommandFailureCode>(adoption) == WorkerStep::Cooldown {
                self.record_wait(&candidate, "acquisition_deferred");
                return Ok(unclaimed_cooldown(&candidate, scope_recheck_delay(&candidate)));
            }
            // A lease may change before fresh authorization or revival.
            if let Some(held) = owner.local(&envelope.agent_id).await {
                if let Some(delay) = ownership::WriteScope::Owned(held).prompt_cooldown(&candidate) {
                    self.record_wait(&candidate, "local_heartbeat_due");
                    return Ok(delay);
                }
            }
        }
        let checked_at = tokio::time::Instant::now();
        let mut readiness_timed_out = false;
        let check = WorkerCheck::Readiness { expired: candidate.queue_expired(&now_rfc3339()) };
        let (readiness, authority) = if turn_worker::<CommandFailureCode>(check) == WorkerStep::Timeout {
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
        if matches!(candidate.receipt.envelope.command, AgentCommand::Interrupt)
            && (checked_at.elapsed() >= Duration::from_millis(100)
                || readiness != CommandReadiness::Ready)
        {
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default();
            tracing::warn!(
                target: "cma_interrupt_timing",
                event = "interrupt_readiness",
                command_id = %format_args!("{:.128}", id.as_str()),
                elapsed_ms = checked_at.elapsed().as_millis() as u64,
                queue_remaining_ms = crate::seconds_from_rfc3339(&candidate.queue_deadline)
                    .map(|seconds| seconds as i64 * 1000 - now.as_millis() as i64),
                outcome = ?readiness,
                "Interrupt readiness delayed or refused"
            );
        } else if !matches!(
            readiness,
            CommandReadiness::Ready
                | CommandReadiness::NeedsPreparation
                | CommandReadiness::WaitingForActiveTurn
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
        let reply = match readiness {
            CommandReadiness::Ready => WorkerReadiness::Ready,
            CommandReadiness::NeedsPreparation => WorkerReadiness::NeedsPreparation,
            CommandReadiness::WaitingForActiveTurn => WorkerReadiness::WaitingForActiveTurn,
            CommandReadiness::WaitingForAttachment => WorkerReadiness::WaitingForAttachment,
            CommandReadiness::Retry => WorkerReadiness::Retry,
            CommandReadiness::Reject(code) => WorkerReadiness::Reject(code),
        };
        match turn_worker(WorkerCheck::Checked { reply }) {
            WorkerStep::Acquire => {}
            // A paused parent is revived by a fenced Sandbox transaction. It
            // parks this exact command without dispatching input to the Agent.
            WorkerStep::Prepare => {
                return self.prepare_unclaimed(id, candidate, authority).await;
            }
            WorkerStep::WaitForTurn => {
                self.record_wait(&candidate, "active_turn_or_attachment");
                let delay = prepare_recheck_delay(&candidate);
                return Ok(unclaimed_cooldown(&candidate, delay));
            }
            WorkerStep::Retry => {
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
            WorkerStep::Reject(code) => {
                return self.reject_without_dispatch(id, &candidate, code).await;
            }
            _ => return Err(CommandLedgerError::Corrupt),
        }
        let authorization = WorkerCheck::Authority {
            revival: matches!(&authority, Some(QueuedCommandAuthorization::Revive(_))),
        };
        if turn_worker::<CommandFailureCode>(authorization) != WorkerStep::Acquire {
            return Err(CommandLedgerError::Corrupt);
        }
        let authority = match authority {
            Some(QueuedCommandAuthorization::Execute(proof)) => Some(proof),
            Some(QueuedCommandAuthorization::Revive(_)) => return Err(CommandLedgerError::Corrupt),
            None => None,
        };
        let scope = self.scope(&candidate, true).await;
        if turn_worker::<CommandFailureCode>(WorkerCheck::Scope { available: scope.is_some() }) == WorkerStep::Cooldown {
            return Ok(unclaimed_cooldown(
                &candidate,
                scope_recheck_delay(&candidate),
            ));
        }
        let scope = scope.ok_or(CommandLedgerError::Corrupt)?;
        if let Some(delay) = scope.prompt_cooldown(&candidate) {
            self.record_wait(&candidate, "acquired_heartbeat_due");
            return Ok(delay);
        }
        scope
            .run(self.claim_and_drive(id, candidate, authority, lane))
            .await
    }

    // Claim, native execution and settlement share this attempt's
    // captured epoch. A successor only reconciles separately read durable evidence.
    async fn claim_and_drive(
        &self,
        id: &AgentCommandId,
        candidate: AdmittedAgentCommand,
        authority: Option<CommandExecutionAuthorization>,
        observed_lane: Option<CommandLane>,
    ) -> Result<Duration, CommandLedgerError> {
        let claim_started_at = tokio::time::Instant::now();
        let now = SystemTime::now();
        let requested_at = rfc3339_at(now);
        let mut expires_at = rfc3339_at(now + LEASE_LIFETIME);
        if matches!(candidate.receipt.envelope.command, AgentCommand::Interrupt) {
            // A lost worker cannot dispatch an unbound Stop after its queue
            // deadline. Do not hold the next message for a full prompt lease.
            match turn_claim_window(
                crate::seconds_from_rfc3339(&requested_at),
                crate::seconds_from_rfc3339(&expires_at),
                crate::seconds_from_rfc3339(&candidate.queue_deadline),
            ) {
                ClaimWindow::Expired => return Ok(Duration::ZERO),
                ClaimWindow::QueueDeadline => expires_at.clone_from(&candidate.queue_deadline),
                ClaimWindow::LeaseDeadline => {}
            }
        }
        let request = CommandClaimRequest {
            agent_id: candidate.receipt.envelope.agent_id.clone(),
            holder: self.holder.clone(),
            now: requested_at,
            expires_at,
        };
        let mut authority = authority;
        // Expiry is capped above. Longer waits need a stored claim that can be renewed.
        let interrupt = matches!(candidate.receipt.envelope.command, AgentCommand::Interrupt);
        let authorized = authority.is_some();
        let inline = |observed| {
            turn_inline(
                interrupt,
                authorized,
                &request.expires_at,
                &candidate.queue_deadline,
                observed,
            )
        };
        let mut lane = observed_lane;
        let mut step = inline(if lane.is_some() {
            InlineObservation::Lane
        } else {
            InlineObservation::NoLaneRead
        });
        if step == InlineStep::ReadLane {
            lane = bounded(self.store.interrupt_lane(&request.agent_id)).await?;
            step = inline(if lane.is_some() {
                InlineObservation::Lane
            } else {
                InlineObservation::NoLane
            });
        }
        if step == InlineStep::Plan {
            let planned = authority
                .as_mut()
                .is_some_and(|a| a.plan_interrupt(&candidate));
            step = inline(if planned {
                InlineObservation::Planned
            } else {
                InlineObservation::PlanRefused
            });
        }
        if step == InlineStep::Predict {
            // The predicted claim is only durable with the conversation transaction.
            let mut proposed = candidate.clone();
            let mut lane = lane.ok_or(CommandLedgerError::Corrupt)?;
            let claimed = lane.claim(&mut proposed, &request)?;
            match inline(if claimed {
                InlineObservation::Claimed
            } else {
                InlineObservation::Busy
            }) {
                InlineStep::Wait => return Ok(unclaimed_cooldown(&candidate, CONTROL_RETRY_DELAY)),
                InlineStep::Execute => {
                    let attempt = tokio::time::timeout(
                        ATTEMPT_BOUND,
                        self.execution.execute_with_authority(&proposed, authority),
                    )
                    .await
                    .unwrap_or(CommandAttempt::Retry);
                    return self.settle(&candidate, None, attempt).await;
                }
                _ => return Err(CommandLedgerError::Corrupt),
            }
        }
        let selected = bounded(
            self.store
                .claim_observed_command(request, id, candidate.revision),
        )
        .await?;
        let Some(command) = selected else {
            // No short lane lease is held while a paused context is revived.
            // Cancellation leaves any admitted lifecycle work durable.
            let current = bounded(self.store.get_command(id))
                .await?
                .ok_or(CommandLedgerError::NotFound)?;
            current.validate()?;
            let mut read = MissedClaim {
                unchanged: current.same_command_as(&candidate),
                followup: None,
                recovery: None,
                ready_append: None,
                interrupt: matches!(current.receipt.envelope.command, AgentCommand::Interrupt),
                next_check: None,
            };
            if turn_missed_claim(read) == MissedStep::Changed {
                return Ok(Duration::ZERO);
            }
            // A prior command can still hold the lane. Recover it under this
            // observation before reading readiness or sampling the retry clock.
            let envelope = &current.receipt.envelope;
            if let Some((agent, parent)) = authority
                .as_ref()
                .and_then(|proof| proof.readiness_target(envelope))
                .filter(|_| envelope.is_interactive_followup())
            {
                read.followup = Some(FollowupTarget {
                    active_parent: parent.status == crate::sandbox::SandboxStatus::Active,
                    ready_agent: agent.status == crate::sandbox::AgentStatus::Ready,
                    blocking_interrupt: agent.conversation.operation.as_ref().is_some_and(|op| {
                        op.blocks_dispatch()
                            && op.intent.kind() == crate::sandbox::AgentOperationKind::Interrupt
                    }),
                });
                if turn_missed_claim(read) == MissedStep::ReadRecovery {
                    read.recovery = Some(bounded(self.store.recover_ended_interrupt(agent)).await?);
                    if turn_missed_claim(read) == MissedStep::Retired {
                        tracing::info!(
                            event = "ended_interrupt_retired",
                            command_id = %envelope.command_id,
                            agent_id = %envelope.agent_id,
                            "Retired an expired Stop after its turn ended"
                        );
                        return Ok(Duration::ZERO);
                    }
                    self.record_wait(&current, "interrupt_recovery_unproven");
                }
            }
            if let Some(proof) = authority
                .as_ref()
                .filter(|proof| proof.ready_append(envelope))
            {
                let target = proof.readiness_target(envelope);
                read.ready_append =
                    Some(AppendWait {
                        operation: target.is_some_and(|(agent, _)| {
                            agent
                                .conversation
                                .operation
                                .as_ref()
                                .is_some_and(|op| op.blocks_dispatch())
                        }),
                        timeout: target.is_some_and(|(agent, _)| {
                            agent
                                .conversation
                                .turn_timeout
                                .as_ref()
                                .is_some_and(|timeout| timeout.blocks_dispatch())
                        }),
                        message: target.is_some_and(|(agent, _)| {
                            agent.conversation.queued_messages.iter().any(|item| {
                                item.state != crate::sandbox::QueuedMessageState::Delivered
                            })
                        }),
                    });
            }
            let mut step = turn_missed_claim(read);
            if step == MissedStep::ReadClock {
                let next = rfc3339_at(SystemTime::now() + UNCLAIMED_RECHECK_DELAY);
                read.next_check = Some(TurnClock {
                    now: crate::seconds_from_rfc3339(&next),
                    deadline: crate::seconds_from_rfc3339(&current.queue_deadline),
                });
                step = turn_missed_claim(read);
            }
            let reason = match step {
                MissedStep::PreviousOperation => "previous_operation",
                MissedStep::TurnTimeout => "turn_timeout",
                MissedStep::PreviousMessage => "previous_message",
                MissedStep::LaneUnclaimed => "lane_unclaimed",
                MissedStep::RecheckControl => {
                    return Ok(unclaimed_cooldown(&current, CONTROL_RETRY_DELAY))
                }
                MissedStep::Prepare => return self.prepare_unclaimed(id, current, None).await,
                _ => return Err(CommandLedgerError::Corrupt),
            };
            self.record_wait(&current, reason);
            return Ok(unclaimed_cooldown(
                &current,
                prepare_recheck_delay(&current),
            ));
        };
        command.validate()?;
        let lease = command
            .work
            .lease
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let claim = &lease.claim;
        let expected = ExpectedClaim {
            agent: candidate.receipt.envelope.agent_id.as_str(),
            holder: &self.holder,
            key: &candidate.key_sha256,
            turn: candidate.target_turn,
            revision: candidate.revision,
        };
        let observed = ClaimedTurn {
            agent: claim.agent_id.as_str(),
            holder: &claim.holder,
            key: &command.key_sha256,
            turn: command.target_turn,
            revision: command.revision,
            dispatched: command.work.dispatch.is_some(),
            lease_until: crate::seconds_from_rfc3339(&lease.expires_at),
        };
        let same_receipt = command.same_receipt_as(&candidate);
        let mut step = turn_claim_receipt(expected, observed, same_receipt, None);
        if step == ClaimReceipt::ReadClock {
            let clock = TurnClock {
                now: crate::seconds_from_rfc3339(&now_rfc3339()),
                deadline: crate::seconds_from_rfc3339(&command.queue_deadline),
            };
            step = turn_claim_receipt(expected, observed, same_receipt, Some(clock));
        }
        match step {
            ClaimReceipt::Corrupt | ClaimReceipt::ReadClock => {
                return Err(CommandLedgerError::Corrupt)
            }
            ClaimReceipt::Stale => return Err(CommandLedgerError::StaleClaim),
            ClaimReceipt::SettleTimeout => {
                return self
                    .settle(
                        &command,
                        Some(claim),
                        CommandAttempt::Reject(CommandFailureCode::QueueTimeout),
                    )
                    .await;
            }
            ClaimReceipt::Drive => {}
        }
        let attempt = self
            .drive(&command, claim, claim_started_at, authority)
            .await;
        if matches!(attempt, CommandAttempt::Retry) {
            self.record_wait(&command, "execution_retry");
        }
        self.settle(&command, Some(claim), attempt).await
    }

    // formal: blocked — Prepare an eligible command and apply a guarded refusal or recheck. | Clock, asynchronous preparation and the retained revival proof | turn_preparation checks the queue window, exact revival authority and observed rejection before pacing. | sandbox::agent_operation_tests::command_driver_tests::preparation::another_workers_claim_fences_a_late_preparation_refusal
    async fn prepare_unclaimed(
        &self,
        id: &AgentCommandId,
        current: AdmittedAgentCommand,
        authority: Option<QueuedCommandAuthorization>,
    ) -> Result<Duration, CommandLedgerError> {
        let now = now_rfc3339();
        let row = PreparationCheck::Row {
            queued: current.status == AgentResponseStatus::Queued,
            dispatched: current.work.dispatch.is_some(),
            lease_until: current.work.lease.as_ref()
                .and_then(|lease| crate::seconds_from_rfc3339(&lease.expires_at)),
            now: crate::seconds_from_rfc3339(&now),
            deadline: crate::seconds_from_rfc3339(&current.queue_deadline),
        };
        if turn_preparation::<CommandFailureCode>(row) == PreparationStep::Stop {
            return Ok(Duration::ZERO);
        }
        let authorization = PreparationCheck::Authority {
            supplied: authority.is_some(),
            exact_revival: matches!(&authority, Some(QueuedCommandAuthorization::Revive(proof))
                if proof.command().same_command_as(&current)),
        };
        let prepare = match (turn_preparation::<CommandFailureCode>(authorization), authority) {
            (PreparationStep::PrepareRevival, Some(QueuedCommandAuthorization::Revive(proof))) => {
                self.execution.prepare_authorized_revival(proof)
            }
            (PreparationStep::PrepareQueued, None) => self.execution.prepare_queued(&current),
            _ => return Err(CommandLedgerError::Corrupt),
        };
        let preparation = tokio::time::timeout(IO_BOUND, prepare)
            .await
            .unwrap_or(Err(CommandPreparationError::TimedOut));
        if let Err(error) = &preparation {
            tracing::warn!(event = "command_preparation", command_id = %id,
                agent_id = %current.receipt.envelope.agent_id,
                boundary = "prepare_queued", error_kind = ?error,
                "Queued command preparation failed");
        }
        let outcome = PreparationCheck::Outcome {
            rejection: match preparation {
                Err(CommandPreparationError::Rejected(code)) => Some(code),
                _ => None,
            },
        };
        if let PreparationStep::Reject(code) = turn_preparation(outcome) {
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
        // Channel preparation or an explicit interruption may have just
        // cancelled the active turn. Revisit its replacement promptly,
        // still reacquiring authority and the lane on the next attempt.
        Ok(unclaimed_cooldown(
            &current,
            prepare_recheck_delay(&current),
        ))
    }

    // formal: blocked — Poll the lease before the timed runtime attempt. | Async biased select | turn_drive preserves the cutoff and renewal-first result. | sandbox::agent_io::worker::renew::renew_cutoff_tests::simultaneous_claim_loss_beats_a_ready_successful_runtime_attempt
    async fn drive(
        &self,
        command: &AdmittedAgentCommand,
        claim: &CommandClaim,
        claim_started_at: tokio::time::Instant,
        authority: Option<CommandExecutionAuthorization>,
    ) -> CommandAttempt {
        let now = tokio::time::Instant::now();
        let remaining = renew::abort_deadline(claim_started_at).saturating_duration_since(now);
        if turn_drive::<CommandAttempt>(DriveObservation::Start {
            remaining: remaining.as_nanos(),
        }) == DriveStep::Abort {
            renew::log_abort_before_execute(claim);
            return CommandAttempt::Retry;
        }
        let renew = Box::pin(renew::maintain_claim_lease(
            self.store.as_ref(),
            claim,
            claim_started_at,
        ));
        let observed = tokio::select! {
            biased;
            () = renew => DriveObservation::Poll {
                renewal_ended: true,
                attempt: DriveAttempt::Unobserved,
            },
            result = tokio::time::timeout(ATTEMPT_BOUND, self.execution.execute_with_authority(command, authority)) => {
                let attempt = match result {
                    Ok(attempt) => DriveAttempt::Completed(attempt),
                    Err(_) => DriveAttempt::TimedOut,
                };
                DriveObservation::Poll { renewal_ended: false, attempt }
            },
        };
        match turn_drive(observed) {
            DriveStep::Settle(attempt) => attempt,
            _ => CommandAttempt::Retry,
        }
    }

    // formal: blocked — Execute exact readback, guarded refusal or release, and bounded pacing. | Async command ledger | turn_settlement and turn_attachment choose the effects after readback and the original clock sample. | sandbox::agent_io::worker::renew::renew_tests::settlement::expired_retries_reconcile_a_dispatch_recovered_after_an_unknown_commit
    async fn settle(
        &self,
        original: &AdmittedAgentCommand,
        claim: Option<&CommandClaim>,
        attempt: CommandAttempt,
    ) -> Result<Duration, CommandLedgerError> {
        // A timeout/failed response may follow a committed binding. Never infer
        // that execution did not occur, and never release/reject from a stale copy.
        let id = &original.receipt.envelope.command_id;
        let current = bounded(self.store.get_command(id))
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        current.validate()?;
        let mut read = TurnReadback {
            same_receipt: current.same_receipt_as(original),
            expected_key: &original.key_sha256,
            key: &current.key_sha256,
            expected_turn: original.target_turn,
            turn: current.target_turn,
            terminal: current.status.is_terminal(),
            dispatch: current
                .work
                .dispatch
                .as_ref()
                .map(|sent| sent.operation_sequence),
            claim: claim.map(turn_claim),
            lease: current.work.lease.as_ref().map(|lease| {
                (
                    turn_claim(&lease.claim),
                    crate::seconds_from_rfc3339(&lease.expires_at),
                )
            }),
            clock: None,
            unchanged_record: current.same_command_as(original),
            queued: current.status == AgentResponseStatus::Queued,
            interrupt: matches!(original.receipt.envelope.command, AgentCommand::Interrupt),
        };
        let outcome = match attempt {
            CommandAttempt::Finished => TurnAttempt::Finished,
            CommandAttempt::Retry => TurnAttempt::Retry,
            CommandAttempt::RetryAttachment => TurnAttempt::RetryAttachment,
            CommandAttempt::Reject(code) => TurnAttempt::Reject(code),
        };
        let mut action = turn_settlement(read, outcome);
        let mut now = None;
        if action == TurnSettlement::ReadClock {
            let sample = now_rfc3339();
            if let Some(claim) = claim.filter(|_| !read.interrupt) {
                current.require_claim(claim, &sample)?;
            }
            read.clock = Some(TurnClock {
                now: crate::seconds_from_rfc3339(&sample),
                deadline: crate::seconds_from_rfc3339(&current.queue_deadline),
            });
            now = Some(sample);
            action = turn_settlement(read, outcome);
        }
        match action {
            TurnSettlement::Corrupt | TurnSettlement::ReadClock => Err(CommandLedgerError::Corrupt),
            TurnSettlement::Terminal | TurnSettlement::Superseded => Ok(Duration::ZERO),
            TurnSettlement::Reconcile => {
                let copied = bounded(self.store.reconcile_command(id)).await?;
                self.execution.result_copied(&copied);
                Ok(Duration::ZERO)
            }
            TurnSettlement::StaleClaim => Err(CommandLedgerError::StaleClaim),
            TurnSettlement::Wait => Ok(unclaimed_cooldown(&current, CONTROL_RETRY_DELAY)),
            TurnSettlement::RejectUnclaimed(code) => {
                self.reject_without_dispatch(id, &current, code).await
            }
            TurnSettlement::TimeoutUnclaimed => {
                self.reject_without_dispatch(id, &current, CommandFailureCode::QueueTimeout)
                    .await
            }
            TurnSettlement::RejectClaimed(code) => {
                let claim = claim.ok_or(CommandLedgerError::StaleClaim)?;
                let now = now.ok_or(CommandLedgerError::Corrupt)?;
                bounded(self.store.reject_command(claim, code, now)).await?;
                Ok(Duration::ZERO)
            }
            TurnSettlement::TimeoutClaimed => {
                let claim = claim.ok_or(CommandLedgerError::StaleClaim)?;
                let now = now.ok_or(CommandLedgerError::Corrupt)?;
                bounded(
                    self.store
                        .reject_command(claim, CommandFailureCode::QueueTimeout, now),
                )
                .await?;
                Ok(Duration::ZERO)
            }
            step @ (TurnSettlement::Release | TurnSettlement::ReleaseForAttachment) => {
                let claim = claim.ok_or(CommandLedgerError::StaleClaim)?;
                let now = now.ok_or(CommandLedgerError::Corrupt)?;
                bounded(self.store.release_command_claim(claim, now.clone())).await?;
                // Keep attachment waits tied to receiver publication and the original row.
                let waiting = step == TurnSettlement::ReleaseForAttachment;
                let append = waiting && !read.interrupt && current.receipt.envelope.is_ordinary_append();
                let floor = Duration::from_secs(5).as_nanos();
                let mut pacing = turn_attachment(waiting, append, None, floor);
                if pacing == AttachmentStep::ReadDelay {
                    let delay = api_message_recheck_delay(
                        &current.receipt.envelope,
                        &current.receipt.admitted_at,
                        &current.queue_deadline,
                        &now,
                    );
                    pacing = turn_attachment(waiting, append, Some(delay.as_nanos()), floor);
                }
                let delay = match pacing {
                    AttachmentStep::Immediate => Duration::ZERO,
                    AttachmentStep::Control => CONTROL_RETRY_DELAY,
                    // The existing API delay is at most fifteen seconds.
                    AttachmentStep::Append(nanos) => Duration::from_nanos(nanos as u64),
                    AttachmentStep::ReadDelay => return Err(CommandLedgerError::Corrupt),
                };
                Ok(unclaimed_cooldown(&current, delay))
            }
        }
    }
}

// formal: no decision — Borrow the four fields of the retained command claim.
pub(super) fn turn_claim(claim: &CommandClaim) -> TurnClaim<'_> {
    TurnClaim {
        agent: claim.agent_id.as_str(),
        command: claim.command_id.as_str(),
        holder: &claim.holder,
        fence: claim.fence,
    }
}

#[cfg(test)]
#[path = "worker_pacing_tests.rs"]
mod pacing_tests;
