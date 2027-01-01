//! Durable command driving. A runtime result never proves absence of an atomic
//! dispatch binding; only the authoritative ledger can decide the next action.

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use cma_conversation_domain::{
    command_attempt::CommandAttempt, command_preparation_error::CommandPreparationError,
    command_readiness::CommandReadiness,
};
use cma_core_store::agent_command_worker_store::{
    finish_command_work_scan, AgentCommandWorkerStore,
};
use cma_sandbox_domain::readiness::{settlement_readback, ReadbackIdentity, SettlementReadback};
use layer2_core::{
    agent_ownership::{OwnershipCoordinator, ReconciliationOwner},
    ids::AgentCommandId,
    now_rfc3339, rfc3339_at,
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, AgentActor, AgentCommand, AgentCommandEnvelope,
            AgentResponseStatus, AgentSourceKind, CommandClaim, CommandClaimRequest,
            CommandExecutionAuthorization, CommandFailureCode, CommandLane, CommandLedgerError,
            CommandRevivalAuthorization, QueuedCommandAuthorization, MAX_COMMAND_RECONCILE_HEADS,
        },
        model_credit::AgentTurnFunding,
        store::{Page, PageRequest},
    },
    AgentId,
};

pub mod claim_rules;
mod discovery;
pub mod discovery_rules;
mod funding;
pub mod lease_attempt;
mod ownership;
mod pacing;
pub mod pacing_rules;
mod record;
mod renew;
pub mod renew_plan;
pub mod run_rules;
pub mod settle_rules;
pub mod waiting_rules;

pub use discovery::{CommandDiscovery, InterruptPickup, ScheduledAgentCommand};

use claim_rules::{
    claim_matches, ended_stop_recovery, lane_wait, late_stop, lease_end, planned_stop, ClaimView,
    LaneWait, LastOperation, LeaseEnd,
};
use pacing::{
    api_message_recheck_delay, bounded, is_channel_message, prepare_recheck_delay,
    scope_recheck_delay, unclaimed_cooldown, unclaimed_recheck_delay,
};
use record::{current_seconds, pause, waiting};
use run_rules::{
    claim_proof, found_command, funding_pause, owner_step, preparable, readiness_report,
    revival_proof, run_step, scanned_stop, OwnerState, OwnerStep, ProofUse, ReadinessReport,
    RunStep,
};
use settle_rules::{
    claimed_settlement, expired_stop, release_pause, unclaimed_settlement, ReleasePaces, Settlement,
};
use waiting_rules::queue_ended;

const IO_BOUND: Duration = Duration::from_secs(15);
const ATTEMPT_BOUND: Duration = Duration::from_secs(45);
const LEASE_LIFETIME: Duration = Duration::from_secs(30);
const UNCLAIMED_RECHECK_DELAY: Duration = Duration::from_secs(15);
const CONTROL_RETRY_DELAY: Duration = Duration::from_millis(500);
const ATTACHMENT_RECHECK_DELAY: Duration = Duration::from_secs(5);

/// Production implements this with actual current credential authorization and
/// the existing context/claimed-operation services. No actor is synthesized from
/// the envelope owner. Preparation may request revival but may never send input.
#[async_trait::async_trait]
pub trait AgentCommandExecution: Send + Sync {
    /// Fresh authority and target checks, with no lifecycle or runtime effects.
    async fn check_queued(&self, command: &AdmittedAgentCommand) -> CommandReadiness;
    // formal: no decision — Return the readiness without an authority. An adapter without a proof leaves the check to the dispatch.
    async fn check_queued_with_authority(
        &self,
        command: &AdmittedAgentCommand,
    ) -> (CommandReadiness, Option<QueuedCommandAuthorization>) {
        (self.check_queued(command).await, None)
    }
    // formal: no decision — Prepare the command that the proof names. An adapter without a use for the proof checks its own.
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
    // formal: no decision — Run the command without the authority. An adapter without a use for the proof checks its own.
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
    store: Arc<dyn AgentCommandWorkerStore>,
    dispatched_recheck_delay: Duration,
    execution: Arc<dyn AgentCommandExecution>,
    ownership: Option<Arc<OwnershipCoordinator>>,
    holder: String,
    ownership_wait_logs: moka::sync::Cache<(AgentCommandId, &'static str), ()>,
    model_funding: Option<Arc<AgentTurnFunding>>,
}

impl AgentCommandWorker {
    // formal: no decision — Build a worker without a pause between rechecks.
    pub fn new(
        store: Arc<dyn AgentCommandWorkerStore>,
        execution: Arc<dyn AgentCommandExecution>,
        holder: String,
    ) -> Result<Arc<Self>, CommandLedgerError> {
        Self::with_recheck_delay(store, execution, holder, Duration::ZERO)
    }

    // formal: no decision — Check the holder by the claim request itself, then build the worker.
    pub fn with_recheck_delay(
        store: Arc<dyn AgentCommandWorkerStore>,
        execution: Arc<dyn AgentCommandExecution>,
        holder: String,
        dispatched_recheck_delay: Duration,
    ) -> Result<Arc<Self>, CommandLedgerError> {
        CommandClaimRequest {
            agent_id: AgentId("validation".into()),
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

    // formal: no decision — Copy the worker with the funding service.
    pub fn with_model_funding(&self, funding: Option<Arc<AgentTurnFunding>>) -> Arc<Self> {
        Arc::new(Self {
            model_funding: funding,
            ..self.clone()
        })
    }

    // formal: no decision — Return the page without the owners.
    pub async fn discover(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
        Ok(self.discover_with_owners(page).await?.0)
    }

    // formal: no decision — Read one page within its bound and return it after the checks of its store contract.
    async fn discover_with_owners(
        &self,
        page: &PageRequest,
    ) -> Result<(Page<AdmittedAgentCommand>, Option<Vec<ReconciliationOwner>>), CommandLedgerError>
    {
        let (result, owners) = bounded(self.store.command_work_page_with_owners(page)).await?;
        // Defend the driver against oversized or nonadvancing adapter pages.
        Ok((finish_command_work_scan(result, page)?, owners))
    }

    // formal: no decision — Run one attempt and sleep for its pause.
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
    // formal: no decision — Run one attempt without a scanned row.
    pub async fn run_scheduled(&self, id: &AgentCommandId) -> Result<Duration, CommandLedgerError> {
        self.run_with_pickup(id, None).await
    }

    /// A control scan already read the durable row. Only use it for the
    /// immediate attempt, whose claim still checks its revision and owner.
    // formal: core — Take one step for one command. | AgentCommandWorkerStore, AgentCommandExecution and clock | Read the record unless the scan already holds an open Stop, check it, settle its money, and take the step. Ask the owner before the authority, and the authority before the claim. A failed read or check keeps its error. Also decided by agent_command_worker::run_rules::scanned_stop, agent_command_worker::run_rules::found_command, agent_command_worker::run_rules::funding_pause, agent_command_worker::run_rules::owner_step, agent_command_worker::run_rules::readiness_report, agent_command_worker::run_rules::claim_proof, agent_command_worker::waiting_rules::queue_ended. | agent_command_worker::run_rules::run_step
    pub async fn run_with_pickup(
        &self,
        id: &AgentCommandId,
        pending: Option<Box<InterruptPickup>>,
    ) -> Result<Duration, CommandLedgerError> {
        let now = current_seconds();
        let (candidate, lane) = match pending {
            Some(pickup) if scanned_stop(waiting(&pickup.command), now) => {
                (Some(pickup.command), Some(pickup.lane))
            }
            _ => (bounded(self.store.get_command(id)).await?, None),
        };
        let Some(candidate) = candidate else {
            // An unconfirmed admission may still be visible in funding discovery.
            return Ok(pause(funding_pause(
                self.model_funding.is_some(),
                UNCLAIMED_RECHECK_DELAY.as_nanos(),
            )));
        };
        candidate.validate()?;
        if !found_command(id.as_str(), candidate.receipt.envelope.command_id.as_str()) {
            return Err(CommandLedgerError::Corrupt);
        }
        let funding_delay = self.reconcile_funding(&candidate).await;
        let work = waiting(&candidate);
        match run_step(work, record::retry_after(&candidate), current_seconds()) {
            RunStep::Ended => return Ok(funding_delay),
            RunStep::Reconcile => {
                return self
                    .reconcile_dispatched(id, &candidate)
                    .await
                    .map(|delay| delay.max(funding_delay));
            }
            RunStep::Pause(seconds) => return Ok(Duration::from_secs(seconds)),
            RunStep::Idle => return Ok(Duration::ZERO),
            RunStep::Open => {}
        }
        let agent_id = &candidate.receipt.envelope.agent_id;
        let owner = self.ownership.as_ref();
        let observed = owner.map(|owner| OwnerState {
            ready: owner.is_ready(),
            busy: owner.new_acquisition_deferred(agent_id),
        });
        match (owner_step(work, current_seconds(), observed), owner) {
            (OwnerStep::Defer, _) => {
                self.record_wait(&candidate, "acquisition_deferred");
                return Ok(unclaimed_cooldown(
                    &candidate,
                    scope_recheck_delay(&candidate),
                ));
            }
            // Defer only. Acquiring ownership or reviving a paused home still
            // requires fresh authorization, and the lease may change during it.
            (OwnerStep::AskLocal, Some(owner)) => {
                if let Some(held) = owner.local(agent_id).await {
                    if let Some(delay) =
                        ownership::WriteScope::Owned(held).prompt_cooldown(&candidate)
                    {
                        self.record_wait(&candidate, "local_heartbeat_due");
                        return Ok(delay);
                    }
                }
            }
            (OwnerStep::AskLocal, None) | (OwnerStep::Open, _) => {}
        }
        let checked_at = tokio::time::Instant::now();
        let mut readiness_timed_out = false;
        let (readiness, authority) = if queue_ended(work.deadline, current_seconds()) {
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
        match readiness_report(
            work.kind,
            checked_at.elapsed().as_millis(),
            record::readiness(readiness),
        ) {
            ReadinessReport::Stop => {
                let now = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default();
                tracing::warn!(
                    target: "cma_interrupt_timing",
                    event = "interrupt_readiness",
                    command_id = %format_args!("{:.128}", id.as_str()),
                    elapsed_ms = checked_at.elapsed().as_millis() as u64,
                    queue_remaining_ms = work.deadline
                        .map(|seconds| seconds as i64 * 1000 - now.as_millis() as i64),
                    outcome = ?readiness,
                    "Interrupt readiness delayed or refused"
                );
            }
            ReadinessReport::NotReady => {
                tracing::warn!(
                    event = "command_readiness",
                    command_id = %id,
                    agent_id = %candidate.receipt.envelope.agent_id,
                    outcome = ?readiness,
                    timed_out = readiness_timed_out,
                    "Queued command is not ready"
                );
            }
            ReadinessReport::Nothing => {}
        }
        match readiness {
            CommandReadiness::Ready => {}
            // A paused parent is revived by a fenced Sandbox transaction. It
            // parks this exact command without dispatching input to the Agent.
            CommandReadiness::NeedsPreparation => {
                return self.prepare_unclaimed(id, candidate, authority).await;
            }
            CommandReadiness::WaitingForActiveTurn | CommandReadiness::WaitingForAttachment => {
                self.record_wait(&candidate, "active_turn_or_attachment");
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
        let held = record::proof(authority.as_ref(), &candidate);
        let authority = match (claim_proof(held), authority) {
            (ProofUse::Use, Some(QueuedCommandAuthorization::Execute(proof))) => Some(proof),
            (ProofUse::Without, _) => None,
            (ProofUse::Use | ProofUse::Refuse, _) => return Err(CommandLedgerError::Corrupt),
        };
        let Some(scope) = self.scope(&candidate, true).await else {
            return Ok(unclaimed_cooldown(
                &candidate,
                scope_recheck_delay(&candidate),
            ));
        };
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
    // formal: core — Claim the observed command and run it, or say what its lane waits for. | AgentCommandWorkerStore, AgentCommandExecution and clock | End the lease of a Stop with its queue. Claim the observed revision, then compare the whole claim before anything runs. Without a claim, leave a changed record to its next reader. Also decided by agent_command_worker::claim_rules::lease_end, agent_command_worker::claim_rules::planned_stop, agent_command_worker::claim_rules::ended_stop_recovery, agent_command_worker::claim_rules::lane_wait, agent_command_worker::claim_rules::late_stop, agent_command_worker::waiting_rules::queue_ended. | agent_command_worker::claim_rules::claim_matches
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
        let work = waiting(&candidate);
        // A lost worker cannot dispatch an unbound Stop after its queue
        // deadline. Do not hold the next message for a full prompt lease.
        match lease_end(
            work,
            layer2_core::seconds_from_rfc3339(&requested_at),
            layer2_core::seconds_from_rfc3339(&expires_at),
        ) {
            LeaseEnd::QueueEnded => return Ok(Duration::ZERO),
            LeaseEnd::AtDeadline => expires_at.clone_from(&candidate.queue_deadline),
            LeaseEnd::Full => {}
        }
        let request = CommandClaimRequest {
            agent_id: candidate.receipt.envelope.agent_id.clone(),
            holder: self.holder.clone(),
            now: requested_at,
            expires_at,
        };
        let mut authority = authority;
        // Expiry is capped above. Longer waits need a stored claim that can be renewed.
        if planned_stop(
            work.kind,
            &request.expires_at,
            &candidate.queue_deadline,
            authority.is_some(),
        ) {
            let lane = match observed_lane {
                Some(lane) => Some(lane),
                None => bounded(self.store.interrupt_lane(&request.agent_id)).await?,
            };
            if let Some(mut lane) = lane {
                if authority
                    .as_mut()
                    .is_some_and(|a| a.plan_interrupt(&candidate))
                {
                    // No lease exists until the conversation transaction commits.
                    // A stale prediction can neither renew nor release a real claim.
                    let mut proposed = candidate.clone();
                    if !lane.claim(&mut proposed, &request)? {
                        return Ok(unclaimed_cooldown(&candidate, CONTROL_RETRY_DELAY));
                    }
                    let attempt = tokio::time::timeout(
                        ATTEMPT_BOUND,
                        self.execution.execute_with_authority(&proposed, authority),
                    )
                    .await
                    .unwrap_or(CommandAttempt::Retry);
                    return self.settle(&candidate, None, attempt).await;
                }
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
            if current != candidate {
                return Ok(Duration::ZERO);
            }
            // A prior command can still hold this lane. An active parent
            // needs no revival. The next attempt checks readiness afresh.
            let envelope = &current.receipt.envelope;
            if let Some((agent, _)) = authority
                .as_ref()
                .and_then(|proof| proof.readiness_target(envelope))
                .filter(|(agent, parent)| {
                    ended_stop_recovery(
                        waiting(&current).kind,
                        parent.status == layer2_core::sandbox::SandboxStatus::Active,
                        agent.status == layer2_core::sandbox::AgentStatus::Ready,
                        record::last_operation(agent),
                    )
                })
            {
                if bounded(self.store.recover_ended_interrupt(agent)).await? {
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
            if let Some(proof) = authority
                .as_ref()
                .filter(|proof| proof.ready_append(&current.receipt.envelope))
            {
                let target = proof.readiness_target(&current.receipt.envelope);
                let (last, timeout_blocks, undelivered) =
                    target.map_or((LastOperation::Absent, false, false), |(agent, _)| {
                        let conversation = &agent.conversation;
                        let timeout = conversation.turn_timeout.as_ref();
                        (
                            record::last_operation(agent),
                            timeout.is_some_and(|timeout| timeout.blocks_dispatch()),
                            conversation.queued_messages.iter().any(|item| {
                                item.state != layer2_core::sandbox::QueuedMessageState::Delivered
                            }),
                        )
                    });
                let reason = match lane_wait(last, timeout_blocks, undelivered) {
                    LaneWait::Operation => "previous_operation",
                    LaneWait::Timeout => "turn_timeout",
                    LaneWait::Message => "previous_message",
                    LaneWait::Lane => "lane_unclaimed",
                };
                self.record_wait(&current, reason);
                return Ok(unclaimed_cooldown(
                    &current,
                    prepare_recheck_delay(&current),
                ));
            }
            // Interrupt needs no revival. If normal preparation pacing would
            // reach expiry, revisit the lane while its original Turn is eligible.
            let recheck_at = rfc3339_at(SystemTime::now() + UNCLAIMED_RECHECK_DELAY);
            if late_stop(
                waiting(&current),
                layer2_core::seconds_from_rfc3339(&recheck_at),
            ) {
                return Ok(unclaimed_cooldown(&current, CONTROL_RETRY_DELAY));
            }
            return self.prepare_unclaimed(id, current, None).await;
        };
        command.validate()?;
        let claim = command
            .work
            .lease
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?
            .claim
            .clone();
        let observed: ClaimView<'_> = record::claim_view(
            &self.holder,
            &candidate.receipt.envelope.agent_id,
            &candidate,
        );
        if !claim_matches(
            observed,
            record::claim_view(&claim.holder, &claim.agent_id, &command),
            command.receipt == candidate.receipt,
            command.work.dispatch.is_some(),
        ) {
            return Err(CommandLedgerError::Corrupt);
        }
        let now = now_rfc3339();
        if queue_ended(
            waiting(&command).deadline,
            layer2_core::seconds_from_rfc3339(&now),
        ) {
            return self
                .settle(
                    &command,
                    Some(&claim),
                    CommandAttempt::Reject(CommandFailureCode::QueueTimeout),
                )
                .await;
        }
        command.require_claim(&claim, &now)?;
        let attempt = self
            .drive(&command, &claim, claim_started_at, authority)
            .await;
        if matches!(attempt, CommandAttempt::Retry) {
            self.record_wait(&command, "execution_retry");
        }
        self.settle(&command, Some(&claim), attempt).await
    }

    // formal: core — Prepare a command that nobody claims, with the proof that was given for it. | AgentCommandWorkerStore, AgentCommandExecution and clock | Nothing starts for a command that is leased or late. A refused preparation is recorded against the observed revision, and every other failure waits for the next attempt. Also decided by agent_command_worker::run_rules::preparable. | agent_command_worker::run_rules::revival_proof
    async fn prepare_unclaimed(
        &self,
        id: &AgentCommandId,
        current: AdmittedAgentCommand,
        authority: Option<QueuedCommandAuthorization>,
    ) -> Result<Duration, CommandLedgerError> {
        if !preparable(waiting(&current), current_seconds()) {
            return Ok(Duration::ZERO);
        }
        let held = record::proof(authority.as_ref(), &current);
        let prepare = match (revival_proof(held), authority) {
            (ProofUse::Use, Some(QueuedCommandAuthorization::Revive(proof))) => {
                self.execution.prepare_authorized_revival(proof)
            }
            (ProofUse::Without, _) => self.execution.prepare_queued(&current),
            (ProofUse::Use | ProofUse::Refuse, _) => return Err(CommandLedgerError::Corrupt),
        };
        let preparation = tokio::time::timeout(IO_BOUND, prepare)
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

    // formal: core — Run a claimed command while its lease is kept. | Tokio clock and AgentCommandExecution | Nothing runs at the safety deadline. The loss of the lease ends the attempt first. | agent_command_worker::lease_attempt::lease_attempt_budget
    async fn drive(
        &self,
        command: &AdmittedAgentCommand,
        claim: &CommandClaim,
        claim_started_at: tokio::time::Instant,
        authority: Option<CommandExecutionAuthorization>,
    ) -> CommandAttempt {
        if renew::claim_expired(claim_started_at) {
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

    // formal: core — Read the record back and settle the attempt. | AgentCommandWorkerStore and clock | A changed identity is corruption, and a command that ended or was bound keeps its own evidence. Only after that does the answer of the attempt count, first without a claim, then for an expired Stop, then under the checked claim. Also decided by agent_command_worker::settle_rules::unclaimed_settlement, agent_command_worker::settle_rules::expired_stop, agent_command_worker::settle_rules::release_pause. | agent_command_worker::settle_rules::claimed_settlement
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
        let expected = ReadbackIdentity {
            key: &original.key_sha256,
            target_turn: original.target_turn,
        };
        let observed = ReadbackIdentity {
            key: &current.key_sha256,
            target_turn: current.target_turn,
        };
        match settlement_readback(
            expected,
            observed,
            current.receipt == original.receipt,
            current.status.is_terminal(),
            current.work.dispatch.is_some(),
        ) {
            SettlementReadback::Corrupt => return Err(CommandLedgerError::Corrupt),
            SettlementReadback::Terminal => return Ok(Duration::ZERO),
            SettlementReadback::ReconcileBound => {
                return bounded(self.store.reconcile_command(id))
                    .await
                    .map(|_| Duration::ZERO);
            }
            SettlementReadback::SettleUnbound => {}
        }
        let now = now_rfc3339();
        let at = layer2_core::seconds_from_rfc3339(&now);
        let work = waiting(&current);
        let answer = record::attempt(attempt);
        let Some(claim) = claim else {
            let code = match unclaimed_settlement(current == *original, work, at, answer) {
                Settlement::Leave => return Ok(Duration::ZERO),
                Settlement::TimedOut => CommandFailureCode::QueueTimeout,
                Settlement::Reject(code) => code,
                Settlement::Corrupt => return Err(CommandLedgerError::Corrupt),
                Settlement::Retry => return Ok(unclaimed_cooldown(&current, CONTROL_RETRY_DELAY)),
            };
            return self.reject_without_dispatch(id, &current, code).await;
        };
        // A Stop lease may end at the queue deadline. Settle the exact
        // expired claim by revision, never by extending its authority.
        let same_claim = current
            .work
            .lease
            .as_ref()
            .is_some_and(|lease| &lease.claim == claim);
        if expired_stop(work, at, same_claim) {
            return self
                .reject_without_dispatch(
                    &claim.command_id,
                    &current,
                    CommandFailureCode::QueueTimeout,
                )
                .await;
        }
        current.require_claim(claim, &now)?;
        match claimed_settlement(work, at, answer) {
            Settlement::Corrupt | Settlement::Leave => Err(CommandLedgerError::Corrupt),
            Settlement::TimedOut => bounded(self.store.reject_command(
                claim,
                CommandFailureCode::QueueTimeout,
                now,
            ))
            .await
            .map(|_| Duration::ZERO),
            Settlement::Retry => {
                bounded(self.store.release_command_claim(claim, now.clone())).await?;
                // Receiver publication wakes this Agent's queued append. Only
                // re-claim on the fallback tick if that wake never arrived.
                let envelope = &current.receipt.envelope;
                let paces = ReleasePaces {
                    control: CONTROL_RETRY_DELAY.as_nanos(),
                    message: api_message_recheck_delay(
                        envelope,
                        &current.receipt.admitted_at,
                        &current.queue_deadline,
                        &now,
                    )
                    .as_nanos(),
                    least: ATTACHMENT_RECHECK_DELAY.as_nanos(),
                };
                let delay = pause(release_pause(
                    attempt == CommandAttempt::RetryAttachment,
                    envelope.is_ordinary_append(),
                    paces,
                ));
                Ok(unclaimed_cooldown(&current, delay))
            }
            Settlement::Reject(code) => bounded(self.store.reject_command(claim, code, now))
                .await
                .map(|_| Duration::ZERO),
        }
    }
}

#[cfg(test)]
mod pacing_tests;
