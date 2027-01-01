//! The transactions of the command worker: reconcile, claim, renew, release, reject and refuse.

use std::future::Future;

use cma_kit_mongo::transactions::is_transient;
use layer2_core::{
    agent_ownership::OwnershipLease,
    diagnostic_context::DiagnosticContext,
    ids::{AgentCommandId, AgentId},
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, CommandClaim, CommandClaimRequest, CommandFailureCode,
            CommandLane, CommandLedgerError,
        },
        store::{AgentConversationMutation, SandboxStoreError},
        Agent,
    },
};
use mongodb::{
    bson::{doc, Document, Timestamp},
    ClientSession,
};

use super::{
    lane_records,
    member_transactions::{MemberTransactions, OpenedSession},
    reconcile_telemetry::{settled, transaction_started, Outcome, SettlementConfirmation},
    reconciliation::{store_refusal, ReconciliationEffects},
    worker_writes::HeldClaim,
    ApplyError,
};
use crate::{
    agent_log_segments::{terminal::Receipt, transaction_scope::TransactionScope},
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    transaction_terminal::{
        guarded::{run_admitted, GuardedSession, GuardedTerminal as _},
        publication::{commit_transaction, CommitOutcome},
    },
    CoreStore,
};

#[doc(hidden)]
pub mod page;
#[doc(hidden)]
pub mod rules;

use rules::{
    next_worker_step, readback_source, worker_session, ChangeKind, NextWorkerStep, ReadbackSource,
    WorkerEnd, WorkerSession,
};

/// What one transaction of the worker does with a command.
pub enum Change {
    Reconcile(AgentCommandId),
    Claim {
        request: CommandClaimRequest,
        observed: Option<(AgentCommandId, u64)>,
    },
    Renew {
        claim: CommandClaim,
        now: String,
        expires_at: String,
    },
    Release {
        claim: CommandClaim,
        now: String,
    },
    Reject {
        claim: CommandClaim,
        now: String,
        code: CommandFailureCode,
    },
}

pub type ChangeResult = (Option<AdmittedAgentCommand>, Option<Outcome>);

/// A command that was never claimed, with the reason why it will not run.
#[derive(Clone, Copy)]
pub struct Refusal<'a> {
    pub expected: &'a AdmittedAgentCommand,
    pub revision: u64,
    pub code: CommandFailureCode,
    pub now: &'a str,
}

/// Steps of the worker whose owners are outside this crate.
pub trait CommandWorkerEffects: MemberTransactions + ReconciliationEffects {
    /// The member whose permission this execution needs, for any Agent.
    fn current_member(&self) -> Option<String>;

    /// Open a session for a write that never changes the member.
    fn open_lease_session(
        &self,
    ) -> impl Future<Output = Result<OpenedSession, CommandLedgerError>> + Send + '_;

    /// Apply the change, and end a rejected message in the log.
    fn change_command<'a>(
        &'a self,
        change: &'a Change,
        scope: &'a mut TransactionScope<'_>,
    ) -> impl Future<Output = Result<(ChangeResult, Option<Receipt>), ApplyError>> + Send + 'a;

    /// Refuse the command, and end its message in the log.
    fn refuse_command<'a>(
        &'a self,
        refusal: Refusal<'a>,
        scope: &'a mut TransactionScope<'_>,
    ) -> impl Future<Output = Result<Option<Receipt>, ApplyError>> + Send + 'a;

    /// Commit a conversation change in a transaction of its own.
    fn commit_conversation(
        &self,
        mutation: AgentConversationMutation,
    ) -> impl Future<Output = Result<(), SandboxStoreError>> + Send + '_;

    /// Whether no row can match this scan now.
    fn scan_is_empty(&self, pending: Document) -> impl Future<Output = bool> + Send + '_;

    fn observe_scan(&self, empty: bool);

    /// The lease in a row of the Agent's owner.
    fn read_owner_lease(&self, row: &Document) -> Option<OwnershipLease>;
}

/// What one attempt leaves for the time after its permit is released.
enum Attempt<T> {
    Committed(T),
    Ended(WorkerEnd, Option<CommandLedgerError>),
    Unknown(T, Option<Receipt>, Option<Timestamp>),
}

impl Change {
    // formal: no decision — Name the kind of this change for the rules.
    fn kind(&self) -> ChangeKind {
        match self {
            Self::Reconcile(_) => ChangeKind::Reconcile,
            Self::Claim { .. } => ChangeKind::Claim,
            Self::Renew { .. } => ChangeKind::Renew,
            Self::Release { .. } => ChangeKind::Release,
            Self::Reject { .. } => ChangeKind::Reject,
        }
    }
}

impl CoreStore {
    // formal: no decision — Claim the next command, or the one that was observed, in one transaction.
    pub async fn claim_command(
        &self,
        effects: &impl CommandWorkerEffects,
        request: CommandClaimRequest,
        observed: Option<(AgentCommandId, u64)>,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        request.validate()?;
        self.change(effects, Change::Claim { request, observed })
            .await
    }

    // formal: no decision — Check the new expiry as a claim and renew the held one.
    pub async fn renew_claim(
        &self,
        effects: &impl CommandWorkerEffects,
        claim: &CommandClaim,
        now: String,
        expires_at: String,
    ) -> Result<(), CommandLedgerError> {
        CommandClaimRequest {
            agent_id: claim.agent_id.clone(),
            holder: claim.holder.clone(),
            now: now.clone(),
            expires_at: expires_at.clone(),
        }
        .validate()?;
        let claim = claim.clone();
        let change = Change::Renew {
            claim,
            now,
            expires_at,
        };
        self.change(effects, change).await.map(|_| ())
    }

    // formal: no decision — Release the held claim.
    pub async fn release_claim(
        &self,
        effects: &impl CommandWorkerEffects,
        claim: &CommandClaim,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        let claim = claim.clone();
        self.change(effects, Change::Release { claim, now })
            .await
            .map(|_| ())
    }

    // formal: no decision — Reject the command of the held claim; an answer without it is a stale claim.
    pub async fn reject_claim(
        &self,
        effects: &impl CommandWorkerEffects,
        claim: &CommandClaim,
        code: CommandFailureCode,
        now: String,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        let claim = claim.clone();
        self.change(effects, Change::Reject { claim, now, code })
            .await?
            .ok_or(CommandLedgerError::StaleClaim)
    }

    // formal: no decision — Reconcile one command in its own transaction, and count and log its outcome.
    pub async fn reconcile_dispatched(
        &self,
        effects: &impl CommandWorkerEffects,
        id: &AgentCommandId,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        let ((command, outcome), attempt) = self
            .change_in_transaction(effects, Change::Reconcile(id.clone()))
            .await?;
        if let Some(outcome) = outcome {
            outcome.record();
            match (outcome, command.as_ref()) {
                (Outcome::Settled, Some(command)) => settled(
                    id,
                    attempt,
                    command.status,
                    SettlementConfirmation::CommitAcknowledged,
                ),
                (Outcome::Blocked(block), command) => block.log(
                    id.as_str(),
                    command.map(|row| row.receipt.envelope.agent_id.as_str()),
                ),
                _ => {}
            }
        }
        command.ok_or(CommandLedgerError::NotFound)
    }

    // formal: no decision — Retire an expired Stop where Agents are owned. An Agent that changed recovers nothing, and every other refusal is passed forward.
    pub async fn recover_ended_interrupt(
        &self,
        effects: &impl CommandWorkerEffects,
        agent: &Agent,
    ) -> Result<bool, CommandLedgerError> {
        if !effects.agents_are_owned() {
            return Ok(false);
        }
        let now = layer2_core::now_rfc3339();
        let Some(mutation) = AgentConversationMutation::ended_interrupt(agent, now) else {
            return Ok(false);
        };
        match effects.commit_conversation(mutation).await {
            Ok(()) => Ok(true),
            Err(SandboxStoreError::Conflict | SandboxStoreError::SequenceConflict) => Ok(false),
            Err(error) => Err(store_refusal(error)),
        }
    }

    // formal: no decision — Read the lane of an Agent; a missing one means a stale claim.
    pub async fn interrupt_lane(&self, agent: &AgentId) -> Result<CommandLane, CommandLedgerError> {
        let lane = self
            .command_lanes()
            .find_one(doc! { "_id": agent.as_str() })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .ok_or(CommandLedgerError::StaleClaim)?;
        lane_records::read(&lane, agent.as_str())
    }

    /// Apply one change on the caller's transaction.
    // formal: no decision — Forward the change to its own writer.
    pub async fn change_command_in_session(
        &self,
        effects: &impl ReconciliationEffects,
        change: &Change,
        session: &mut ClientSession,
    ) -> Result<ChangeResult, ApplyError> {
        let (claim, now, held) = match change {
            Change::Reconcile(id) => {
                let (command, outcome) = DiagnosticContext::current()
                    .with_phase("command_reconcile")
                    .scope(self.reconcile_command(effects, id, session))
                    .await?;
                return Ok((Some(command), Some(outcome)));
            }
            Change::Claim { request, observed } => {
                let claimed = self
                    .claim_next_command_in_session(effects, request, observed.as_ref(), session)
                    .await?;
                return Ok((claimed, None));
            }
            Change::Renew {
                claim,
                now,
                expires_at,
            } => (claim, now, HeldClaim::Renew { expires_at }),
            Change::Release { claim, now } => (claim, now, HeldClaim::Release),
            Change::Reject { claim, now, code } => (claim, now, HeldClaim::Reject { code: *code }),
        };
        let command = self
            .change_held_claim(effects, claim, now, held, session)
            .await?;
        Ok((Some(command), None))
    }

    // formal: no decision — Keep the command of the change.
    async fn change(
        &self,
        effects: &impl CommandWorkerEffects,
        change: Change,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.change_in_transaction(effects, change)
            .await
            .map(|((command, _), _)| command)
    }

    /// Lease changes fence the Sandbox, the command and the lane of the Agent.
    /// Only the end of a message in the log can also write the member.
    // formal: core — Run one change in its own transaction, under the permission that it needs, and start again only after an attempt that certainly wrote nothing. | MongoDB driver, member admission and command ledger | Ask for the member once. An unknown commit is read back after the permit is released, and a refusal is passed forward after the abort. Also decided by agent_commands::command_worker::rules::worker_session. | agent_commands::command_worker::rules::next_worker_step
    async fn change_in_transaction(
        &self,
        effects: &impl CommandWorkerEffects,
        change: Change,
    ) -> Result<(ChangeResult, usize), CommandLedgerError> {
        let member = effects.current_member();
        let opening = worker_session(change.kind(), member.is_some());
        for attempt in 1..=TRANSACTION_ATTEMPTS {
            let (mut session, admission) = match opening {
                WorkerSession::WithoutPermit => effects.open_lease_session().await?,
                WorkerSession::Admitted => {
                    effects
                        .open_session(member.as_deref(), "command_worker")
                        .await?
                }
            };
            let step = run_admitted(admission, || {
                attempt_change(effects, &change, attempt, &mut session)
            })
            .await?;
            let (end, result, refusal) = match step {
                Attempt::Committed(result) => return Ok((result, attempt)),
                Attempt::Ended(end, refusal) => (end, None, refusal),
                Attempt::Unknown(result, receipt, at) => {
                    let receipt = receipt.as_ref();
                    let stored = self
                        .change_is_stored(effects, &result, receipt, attempt, at)
                        .await?;
                    (WorkerEnd::CommitUnknown { stored }, Some(result), None)
                }
            };
            let unavailable = CommandLedgerError::Unavailable;
            match next_worker_step(end) {
                NextWorkerStep::AfterYield => tokio::task::yield_now().await,
                NextWorkerStep::AtOnce => {}
                NextWorkerStep::Answer => {
                    return result.map(|result| (result, attempt)).ok_or(unavailable)
                }
                NextWorkerStep::Refuse => return Err(refusal.unwrap_or(unavailable)),
                NextWorkerStep::Unavailable => return Err(unavailable),
            }
        }
        Err(CommandLedgerError::Conflict)
    }

    // formal: core — Read back what an unknown commit should have written. | MongoDB driver and log receipt | A settlement without its receipt is only observed for the log and stays unconfirmed. | agent_commands::command_worker::rules::readback_source
    async fn change_is_stored(
        &self,
        effects: &impl CommandWorkerEffects,
        (command, outcome): &ChangeResult,
        receipt: Option<&Receipt>,
        attempt: usize,
        at: Option<Timestamp>,
    ) -> Result<bool, CommandLedgerError> {
        let blocked = match outcome {
            Some(Outcome::Blocked(block)) => Some(*block),
            _ => None,
        };
        let source = readback_source(command.is_some(), blocked.is_some());
        if let (ReadbackSource::Block, Some(command), Some(block)) = (source, command, blocked) {
            let id = command.receipt.envelope.command_id.as_str();
            return self.confirmed_reconciliation_block(id, block, at).await;
        }
        let stored = effects.receipt_is_stored(receipt, at).await?;
        if let (false, Some(command), Some(Outcome::Settled)) = (stored, command, outcome) {
            Box::pin(self.observe_command_settlement(command, attempt, at)).await;
        }
        Ok(stored)
    }

    /// Refuse a command that no worker claimed, in a transaction of its own.
    // formal: core — Refuse the unclaimed command under the member's permission, and start again only after an attempt that certainly wrote nothing. | MongoDB driver, member admission and command ledger | Ask for the member once. An unknown commit is read back after the permit is released, and a refusal is passed forward after the abort. | agent_commands::command_worker::rules::next_worker_step
    pub async fn refuse_unclaimed_command(
        &self,
        effects: &impl CommandWorkerEffects,
        refusal: Refusal<'_>,
    ) -> Result<(), CommandLedgerError> {
        let member = effects.owner_member(&refusal.expected.receipt.envelope.agent_id);
        for _ in 0..TRANSACTION_ATTEMPTS {
            let (mut session, admission) = effects
                .open_session(member.as_deref(), "command_refuse")
                .await?;
            let step = run_admitted(admission, || {
                attempt_refusal(effects, refusal, &mut session)
            })
            .await?;
            let (end, refused) = match step {
                Attempt::Committed(()) => return Ok(()),
                Attempt::Ended(end, refused) => (end, refused),
                Attempt::Unknown((), receipt, at) => {
                    let stored = effects.receipt_is_stored(receipt.as_ref(), at).await?;
                    (WorkerEnd::CommitUnknown { stored }, None)
                }
            };
            match next_worker_step(end) {
                NextWorkerStep::AfterYield | NextWorkerStep::AtOnce => {}
                NextWorkerStep::Answer => return Ok(()),
                NextWorkerStep::Refuse => {
                    return Err(refused.unwrap_or(CommandLedgerError::Unavailable))
                }
                NextWorkerStep::Unavailable => return Err(CommandLedgerError::Unavailable),
            }
        }
        Err(CommandLedgerError::Conflict)
    }
}

// formal: no decision — Run one transaction of the change and report how it ended.
async fn attempt_change(
    effects: &impl CommandWorkerEffects,
    change: &Change,
    attempt: usize,
    session: &mut GuardedSession,
) -> Result<Attempt<ChangeResult>, CommandLedgerError> {
    let reconciling = change.kind() == ChangeKind::Reconcile;
    let mut scope = TransactionScope::start(session)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    if reconciling {
        transaction_started(attempt);
    }
    let applied = Box::pin(effects.change_command(change, &mut scope)).await;
    Ok(finish_attempt(applied, reconciling, scope.release()).await)
}

// formal: no decision — Run one transaction of the refusal and report how it ended.
async fn attempt_refusal(
    effects: &impl CommandWorkerEffects,
    refusal: Refusal<'_>,
    session: &mut GuardedSession,
) -> Result<Attempt<()>, CommandLedgerError> {
    let mut scope = TransactionScope::start(session)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    let refused = Box::pin(effects.refuse_command(refusal, &mut scope)).await;
    let refused = refused.map(|receipt| ((), receipt));
    Ok(finish_attempt(refused, false, scope.release()).await)
}

// formal: no decision — Commit an applied change or abort a refused one, and name the end for the rule.
async fn finish_attempt<T>(
    applied: Result<(T, Option<Receipt>), ApplyError>,
    reconciling: bool,
    session: &mut ClientSession,
) -> Attempt<T> {
    let (result, receipt) = match applied {
        Ok(applied) => applied,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return match error {
                ApplyError::Domain(error) => {
                    let conflict = error == CommandLedgerError::Conflict;
                    let end = WorkerEnd::Refused {
                        conflict,
                        reconciling,
                    };
                    Attempt::Ended(end, Some(error))
                }
                ApplyError::Driver(error) => {
                    let transient = is_transient(&error);
                    Attempt::Ended(WorkerEnd::Driver { transient }, None)
                }
            };
        }
    };
    match commit_transaction(session).await {
        CommitOutcome::Committed => Attempt::Committed(result),
        CommitOutcome::Retry(_) => Attempt::Ended(WorkerEnd::CommitAborted, None),
        CommitOutcome::Unknown(_) => Attempt::Unknown(result, receipt, session.operation_time()),
        CommitOutcome::Failed(_) => Attempt::Ended(WorkerEnd::CommitFailed, None),
    }
}
