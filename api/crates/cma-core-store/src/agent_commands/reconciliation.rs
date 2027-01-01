//! Fold the log of one sent command into its ledger on the caller's transaction.

use std::future::Future;

use layer2_core::{
    agent_ownership::execution_owner,
    ids::AgentCommandId,
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, AgentCommandEnvelope, AgentResponseStatus, CommandEvidence,
            CommandFailureCode, CommandLane, CommandLedgerError,
        },
        binding::BindingConversationAuthority,
        store::SandboxStoreError,
        Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, FirstMessageDelivery,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    lane_records,
    legacy_evidence::{self, evidence_error, log_failure, EvidenceError},
    published_response,
    queued_cancellation::QueuedInputEffects,
    reconcile_telemetry::Outcome,
    reconciliation_filter::Reason,
    reconciliation_park::{blocked, stop_response_recheck, unchecked_predecessor_park},
    records,
    turn_cancel::TurnCancelEffects,
    ApplyError,
};
use crate::{
    agent_log_segments::{
        command_evidence::{read_transaction, ReadError},
        conversation::ConversationReceipt,
        require_agent_version,
    },
    sandbox_storage::{agent_records::read_agent, records::require_version},
    worktrees::rules::cas_matched_one,
    CoreStore,
};

#[doc(hidden)]
pub mod rules;

use rules::{
    command_fold, command_is_open, ended_evidence, failure_is_final, first_message_awaits,
    fold_fence, fold_reason, fold_result, fold_write, lane_damage, message_was_interrupted,
    read_refusal, refusal_blocks, retry_proof_step, stop_step, turn_is_kept, CommandFold,
    EndedEvidence, EndedMessage, FoldFence, FoldReason, FoldResult, FoldWrite, LaneDamage,
    ReadRefusal, RetryProof, StopStep, StoredCommand,
};

/// Steps of a reconciliation whose owners are outside this crate. Every one
/// runs on the caller's transaction.
pub trait ReconciliationEffects: TurnCancelEffects + QueuedInputEffects {
    /// The build that a blocked command names as its source.
    fn build_source(&self) -> &str;

    /// Whether only the owner of an Agent may write it.
    fn agents_are_owned(&self) -> bool;

    /// The authority under which the conversation of this command may still retry.
    fn continuation_retry_proof<'a>(
        &'a self,
        envelope: &'a AgentCommandEnvelope,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<BindingConversationAuthority>, ApplyError>> + Send + 'a;

    /// Fence the Agent under the owner of this execution.
    fn fence_agent_owner<'a>(
        &'a self,
        agent: &'a AgentId,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(), ApplyError>> + Send + 'a;
}

/// Why a command is not folded: its row is blocked under a reason, or the
/// transaction ends with a refusal.
enum Halt {
    Block {
        reason: Reason,
        agent: Option<Document>,
        lane: Option<Document>,
    },
    Refuse(ApplyError),
}

impl Halt {
    // formal: no decision — Block under this reason and bind the rows that were read for it.
    fn block(reason: Reason, agent: Option<&Document>, lane: Option<&Document>) -> Self {
        Self::Block {
            reason,
            agent: agent.cloned(),
            lane: lane.cloned(),
        }
    }
}

impl<E: Into<ApplyError>> From<E> for Halt {
    // formal: no decision — Keep every refusal as it is.
    fn from(error: E) -> Self {
        Self::Refuse(error.into())
    }
}

/// The Agent and the lane of one sent command, as stored and as read.
struct ReconciledRows {
    agent_row: Document,
    agent: Agent,
    lane_row: Document,
    lane: CommandLane,
}

// formal: core — Name a store refusal in the words of the ledger. | Layer 2 store error | Name the refusal for the rule. | agent_commands::reconciliation::rules::read_refusal
pub fn store_refusal(error: SandboxStoreError) -> CommandLedgerError {
    match read_refusal(log_failure(&error)) {
        ReadRefusal::Conflict => CommandLedgerError::Conflict,
        ReadRefusal::Corrupt => CommandLedgerError::Corrupt,
        ReadRefusal::Unavailable => CommandLedgerError::Unavailable,
    }
}

// formal: no decision — Name the refusal of the ledger for the rule.
fn refused_with(error: &CommandLedgerError) -> ReadRefusal {
    match error {
        CommandLedgerError::Corrupt => ReadRefusal::Corrupt,
        CommandLedgerError::Conflict => ReadRefusal::Conflict,
        _ => ReadRefusal::Unavailable,
    }
}

// formal: no decision — Name the turn to which this command was sent.
fn sent_turn(command: &AdmittedAgentCommand) -> Option<u64> {
    let dispatch = command.work.dispatch.as_ref();
    dispatch.map(|dispatch| dispatch.turn_sequence)
}

// formal: no decision — Compare the entry with a failed first message.
fn fails_first_message(entry: &AgentLogEntry) -> bool {
    matches!(
        entry.kind,
        AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::Failed,
            ..
        }
    )
}

/// Read what the log proves about a command, and whether the log has the older form.
// formal: no decision — Read the certified log, or the older one when the Agent has no certified log, and keep the first refusal under its own reason.
pub async fn command_evidence(
    effects: &impl TurnCancelEffects,
    (agent, row): (&Agent, &Document),
    command: &AdmittedAgentCommand,
    publication: Option<&ConversationReceipt>,
    session: &mut ClientSession,
) -> Result<(CommandEvidence, bool), EvidenceError> {
    let logs = effects.agent_logs();
    match read_transaction(logs, agent, row, command, session).await {
        Ok(Some(evidence)) => Ok((evidence, false)),
        // The segmented reader returns None exclusively for legacy roots.
        Ok(None) => legacy_evidence::read(logs, agent, row, command, publication, session)
            .await
            .map(|evidence| (evidence, true)),
        Err(ReadError::Read(error)) => Err(evidence_error(error, false)),
        Err(ReadError::Missing) => Err(EvidenceError::Block(Reason::MissingEvidence)),
        Err(ReadError::Contradiction) => Err(EvidenceError::Block(Reason::InvalidEvidence)),
    }
}

impl CoreStore {
    /// Fold the command of a first message that this publication has failed.
    // formal: no decision — Settle the first message with the entries of this publication.
    pub async fn settle_interrupted_first_message(
        &self,
        effects: &impl ReconciliationEffects,
        current: &Agent,
        logs: &[AgentLogEntry],
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        self.settle_first_message(effects, current, (Some(logs), &[]), session)
            .await
    }

    /// Settle the command of an open first message, or confirm that its caller settles it.
    // formal: no decision — Settle the first message with the commands that its caller settles.
    pub async fn settle_bound_first_message(
        &self,
        effects: &impl ReconciliationEffects,
        current: &Agent,
        pending: &[AdmittedAgentCommand],
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        self.settle_first_message(effects, current, (None, pending), session)
            .await
    }

    // formal: core — Settle the command of an open first message and require that it ended with its turn or its runtime. | MongoDB driver, command ledger and first message binding | The binding must name the command before its turn is compared. A command that had ended before is compared with its evidence again, and any difference is a conflict. Also decided by agent_commands::reconciliation::rules::turn_is_kept, agent_commands::reconciliation::rules::message_was_interrupted, agent_commands::reconciliation::rules::ended_evidence. | agent_commands::reconciliation::rules::first_message_awaits
    async fn settle_first_message(
        &self,
        effects: &impl ReconciliationEffects,
        current: &Agent,
        (published, pending): (Option<&[AgentLogEntry]>, &[AdmittedAgentCommand]),
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let conflict = || ApplyError::from(CommandLedgerError::Conflict);
        let first = current.conversation.first_message.as_ref();
        let binding = first.and_then(|first| first.common_binding.as_ref());
        let awaits = first_message_awaits(
            published.map(|logs| logs.iter().any(fails_first_message)),
            first.map(|first| first.is_terminal()),
            binding.is_some(),
        );
        let (true, Some(first), Some(binding)) = (awaits, first, binding) else {
            return Ok(());
        };
        let id = &binding.receipt().envelope.command_id;
        let settled_by_caller = pending
            .iter()
            .find(|command| &command.receipt.envelope.command_id == id);
        if let Some(command) = settled_by_caller {
            binding.require_command(command)?;
            if !turn_is_kept(sent_turn(command), first.turn_sequence) {
                return Err(conflict());
            }
            return Ok(());
        }
        let (command, outcome) = Box::pin(self.reconcile_command(effects, id, session)).await?;
        binding.require_command(&command)?;
        let failure = command.work.failure.as_ref();
        let interrupted = message_was_interrupted(EndedMessage {
            kept_turn: turn_is_kept(sent_turn(&command), first.turn_sequence),
            cancelled: command.status == AgentResponseStatus::Cancelled,
            failed: command.status == AgentResponseStatus::Failed,
            has_failure: failure.is_some(),
            runtime_lost: failure
                .is_some_and(|failure| failure.code == CommandFailureCode::RuntimeLost),
        });
        if !interrupted {
            return Err(conflict());
        }
        let settled = matches!(outcome, Outcome::Settled);
        if ended_evidence(settled, None) == EndedEvidence::Accept {
            return Ok(());
        }
        // A command that had already ended was left unchanged. Read its source
        // again in this transaction to reject a contradictory receipt.
        let row = self
            .agents()
            .find_one(doc! {"_id": current.id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or_else(conflict)?;
        let agent = read_agent(&row, effects.agent_row_repairs()).map_err(store_refusal)?;
        let (evidence, _) = command_evidence(effects, (&agent, &row), &command, None, session)
            .await
            .map_err(|error| match error {
                EvidenceError::Apply(error) => error,
                _ => conflict(),
            })?;
        let same_end = evidence.matches_terminal_observation(&command, &agent)?;
        if ended_evidence(settled, Some(same_end)) != EndedEvidence::Accept {
            return Err(conflict());
        }
        Ok(())
    }

    /// Fold the log of one command into its ledger.
    // formal: no decision — Read the command and reconcile it; an absent command is not found.
    pub async fn reconcile_command(
        &self,
        effects: &impl ReconciliationEffects,
        id: &AgentCommandId,
        session: &mut ClientSession,
    ) -> Result<(AdmittedAgentCommand, Outcome), ApplyError> {
        let document = self
            .command_rows()
            .find_one(doc! { "_id": id.as_str() })
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        let command = records::read(&document)?;
        self.reconcile_record(effects, &document, command, None, session)
            .await
    }

    /// Fold the command that started this turn on the original publication session.
    // formal: no decision — Reconcile the command that Layer 2 names as the origin of this published response, and leave any other one alone.
    pub async fn settle_published_response(
        &self,
        effects: &impl ReconciliationEffects,
        previous: &Agent,
        turn: u64,
        publication: &ConversationReceipt,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let candidate = published_response::read(
            &self.agent_log_rows(),
            &self.command_rows(),
            &previous.id,
            turn,
            session,
            store_refusal,
        )
        .await?
        .filter(|(_, command)| command.is_published_response(previous, turn));
        if let Some((document, command)) = candidate {
            Box::pin(self.reconcile_record(
                effects,
                &document,
                command,
                Some(publication),
                session,
            ))
            .await?;
        }
        Ok(())
    }

    // formal: no decision — Fold the command, record the block that the fold asks for, and return a blocked command as it is stored.
    async fn reconcile_record(
        &self,
        effects: &impl ReconciliationEffects,
        document: &Document,
        mut command: AdmittedAgentCommand,
        publication: Option<&ConversationReceipt>,
        session: &mut ClientSession,
    ) -> Result<(AdmittedAgentCommand, Outcome), ApplyError> {
        let folded = self
            .fold_command(effects, document, &mut command, publication, session)
            .await;
        let (reason, agent, lane) = match folded {
            Ok(outcome) => return Ok((command, outcome)),
            Err(Halt::Refuse(error)) => return Err(error),
            Err(Halt::Block {
                reason,
                agent,
                lane,
            }) => (reason, agent, lane),
        };
        let block = self
            .record_reconciliation_block_in_session(
                document,
                reason,
                agent.as_ref(),
                lane.as_ref(),
                effects.build_source(),
                session,
            )
            .await?;
        Ok((records::read(document)?, Outcome::Blocked(block)))
    }

    // formal: core — Fold the log of an open command and write what the fold changed. | MongoDB driver, command ledger and Layer 2 command evidence | Check a stored Stop first, then read the Agent, the lane and the evidence. A Stop is checked against its target after the fold and before any write, and the parent is fenced before the command. Also decided by agent_commands::reconciliation::rules::command_fold, agent_commands::reconciliation::rules::fold_fence, agent_commands::reconciliation::rules::fold_write, agent_commands::reconciliation::rules::fold_result. | agent_commands::reconciliation::rules::command_is_open
    async fn fold_command(
        &self,
        effects: &impl ReconciliationEffects,
        document: &Document,
        command: &mut AdmittedAgentCommand,
        publication: Option<&ConversationReceipt>,
        session: &mut ClientSession,
    ) -> Result<Outcome, Halt> {
        let cancel = self
            .checked_cancel(effects, document, command, Some(&mut *session))
            .await?;
        let (stop, recorded_loss) = (cancel.is_some(), stop_response_recheck(document));
        let unchecked = unchecked_predecessor_park(document);
        if !command_is_open(StoredCommand {
            sent: command.work.dispatch.is_some(),
            ended: command.status.is_terminal(),
            blocked: blocked(document),
            unchecked,
        }) {
            return Ok(Outcome::Unchanged);
        }
        let rows = self
            .reconciled_rows(effects, command, stop, session)
            .await?;
        let (evidence, legacy) = self
            .open_command_evidence(effects, &rows, command, publication, session)
            .await?;
        let agent = &rows.agent;
        let missed_end = evidence.verified_missed_interrupt(command, agent);
        let fold = command_fold(stop, missed_end.is_some());
        if let (CommandFold::EndedStop, Some(cutoff)) = (fold, missed_end) {
            let settled = self
                .recover_missed_interrupt(effects, agent, cutoff, command, session)
                .await?;
            if let Some(settled) = settled {
                *command = settled;
                return Ok(Outcome::Settled);
            }
        }
        let deferred = evidence.has_source_deferred();
        let retry_proof = self
            .current_retry_proof(effects, deferred, command, &rows, session)
            .await?;
        let revision = command.revision;
        let mut lane = rows.lane.clone();
        let changed = match fold {
            CommandFold::EndedStop | CommandFold::PendingStop => {
                evidence.apply_pending_interrupt(command, &mut lane, agent)
            }
            CommandFold::Command => evidence.apply_with_continuation_retry(
                command,
                &mut lane,
                agent,
                retry_proof.is_some(),
            ),
        }
        .map_err(|error| refused_fold(error, &rows, (deferred, legacy, recorded_loss.is_some())))?;
        let delivery = command.work.observation.as_ref().map(|seen| seen.delivery);
        let final_failure = failure_is_final(
            command.status == AgentResponseStatus::Failed,
            delivery == Some(AgentOperationDelivery::PreWriteFailed),
            delivery == Some(AgentOperationDelivery::RuntimeLost),
        );
        match stop_step(final_failure, stop, recorded_loss.is_some(), unchecked) {
            StopStep::Continue => {}
            StopStep::ConfirmCheck => {
                self.confirm_stop_response_checked(document, session)
                    .await?;
                *command = records::read(document)?;
                return Ok(Outcome::Unchanged);
            }
            // Losing this exact target is irreversible. The control write serializes
            // against cutoff publication and leaves the response, lane and budget alone.
            StopStep::KeepLoss => {
                if let Some(reason) = recorded_loss {
                    return Err(Halt::block(reason, None, None));
                }
            }
            StopStep::CheckTarget => {
                if let Some(cancel) = &cancel {
                    let lost = self
                        .lost_cancel_reason(command, agent, cancel, session)
                        .await?;
                    if let Some(reason) = lost {
                        return Err(Halt::block(reason, None, None));
                    }
                }
            }
        }
        match fold_fence(deferred, changed) {
            FoldFence::Without => {}
            FoldFence::Command => {
                if !self.fence_command_parent(Some(agent), session).await? {
                    return Err(CommandLedgerError::Conflict.into());
                }
            }
            FoldFence::DeferredStart => {
                self.fence_deferred_start(effects, agent, retry_proof.as_ref(), session)
                    .await?;
            }
        }
        // Cursor progress often leaves an already released lane unchanged.
        // The parent fence and command revision still guard the same transaction.
        match fold_write(changed, lane == rows.lane) {
            FoldWrite::Without => {}
            FoldWrite::Command => {
                self.write_released_command(effects, command, revision, session)
                    .await?;
            }
            FoldWrite::CommandAndLane => {
                self.write_command_and_lane(effects, command, revision, &lane, session)
                    .await?;
            }
        }
        Ok(match fold_result(changed, command.status.is_terminal()) {
            FoldResult::Unchanged => Outcome::Unchanged,
            FoldResult::Settled => Outcome::Settled,
            FoldResult::Advanced => Outcome::Advanced,
        })
    }

    // formal: core — Read the Agent and then the lane of an open command, and block the command for a row that no later attempt can read. | MongoDB driver, Agent and lane records | A missing row and an unsupported version block it at once. Also decided by agent_commands::reconciliation::rules::lane_damage. | agent_commands::reconciliation::rules::refusal_blocks
    async fn reconciled_rows(
        &self,
        effects: &impl ReconciliationEffects,
        command: &AdmittedAgentCommand,
        stop: bool,
        session: &mut ClientSession,
    ) -> Result<ReconciledRows, Halt> {
        let id = command.receipt.envelope.agent_id.as_str();
        let agent_row = self
            .agents()
            .find_one(doc! { "_id": id })
            .session(&mut *session)
            .await?
            .ok_or_else(|| Halt::block(Reason::MissingAgent, None, None))?;
        let block = |reason| Halt::block(reason, Some(&agent_row), None);
        require_agent_version(&agent_row).map_err(|_| block(Reason::UnsupportedAgent))?;
        let agent = read_agent(&agent_row, effects.agent_row_repairs()).map_err(|error| {
            let error = store_refusal(error);
            if refusal_blocks(refused_with(&error), stop) {
                block(Reason::AgentRead)
            } else {
                error.into()
            }
        })?;
        let lane_row = self
            .command_lanes()
            .find_one(doc! { "_id": id })
            .session(&mut *session)
            .await?
            .ok_or_else(|| block(Reason::MissingLane))?;
        require_version(&lane_row).map_err(|_| block(Reason::UnsupportedLane))?;
        let lane = lane_records::read(&lane_row, id).map_err(|error| {
            if !refusal_blocks(refused_with(&error), false) {
                return error.into();
            }
            let reason = match lane_damage(lane_records::invalid_counters(&lane_row)) {
                LaneDamage::Counters => Reason::InvalidLane,
                LaneDamage::Record => Reason::LaneRead,
            };
            Halt::block(reason, Some(&agent_row), Some(&lane_row))
        })?;
        Ok(ReconciledRows {
            agent_row,
            agent,
            lane_row,
            lane,
        })
    }

    // formal: no decision — Read the evidence of an open command, fence the entry of an older log that contradicts it, and block the command under the reason of the reader.
    async fn open_command_evidence(
        &self,
        effects: &impl ReconciliationEffects,
        rows: &ReconciledRows,
        command: &AdmittedAgentCommand,
        publication: Option<&ConversationReceipt>,
        session: &mut ClientSession,
    ) -> Result<(CommandEvidence, bool), Halt> {
        let source = (&rows.agent, &rows.agent_row);
        let reason = match command_evidence(effects, source, command, publication, session).await {
            Ok(evidence) => return Ok(evidence),
            Err(EvidenceError::Apply(error)) => return Err(error.into()),
            Err(EvidenceError::Block(reason)) => reason,
            Err(EvidenceError::LegacyContradiction(sequence)) => {
                self.fence_legacy_reconciliation_evidence_in_session(
                    &rows.agent.id,
                    sequence,
                    session,
                )
                .await?;
                Reason::InvalidEvidence
            }
        };
        Err(Halt::block(reason, Some(&rows.agent_row), None))
    }

    // formal: core — Read the authority under which a deferred start may retry. | Agent ownership and binding records | Without the owner of this execution the claim is stale. A damaged binding blocks the command. Also decided by agent_commands::reconciliation::rules::refusal_blocks. | agent_commands::reconciliation::rules::retry_proof_step
    async fn current_retry_proof(
        &self,
        effects: &impl ReconciliationEffects,
        deferred: bool,
        command: &AdmittedAgentCommand,
        rows: &ReconciledRows,
        session: &mut ClientSession,
    ) -> Result<Option<BindingConversationAuthority>, Halt> {
        // The ledger fold can run anywhere. Only a deferred start writes the Agent,
        // so tell the scheduler when the durable evidence needs an owner.
        let has_owner = execution_owner().is_some();
        match retry_proof_step(deferred, effects.agents_are_owned(), has_owner) {
            RetryProof::Without => return Ok(None),
            RetryProof::MissingOwner => return Err(CommandLedgerError::StaleClaim.into()),
            RetryProof::Read => {}
        }
        effects
            .continuation_retry_proof(&command.receipt.envelope, session)
            .await
            .map_err(|error| match &error {
                ApplyError::Domain(domain) if refusal_blocks(refused_with(domain), false) => {
                    Halt::block(Reason::ContinuationRead, Some(&rows.agent_row), None)
                }
                _ => error.into(),
            })
    }

    // formal: core — Hold the parent, the owner, the conversation and the revision of the Agent whose start was deferred. | MongoDB driver, Agent ownership and binding records | Take the four fences in this order. A lost parent or another revision is a conflict. | worktrees::rules::cas_matched_one
    async fn fence_deferred_start(
        &self,
        effects: &impl ReconciliationEffects,
        agent: &Agent,
        proof: Option<&BindingConversationAuthority>,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        if !self.fence_present_parent(agent, session).await? {
            return Err(CommandLedgerError::Conflict.into());
        }
        effects.fence_agent_owner(&agent.id, session).await?;
        effects.conversation_authority(proof, session).await?;
        let revision = i64::try_from(agent.revision).map_err(|_| CommandLedgerError::Corrupt)?;
        let fenced = self
            .agents()
            .update_one(
                doc! {"_id": agent.id.as_str(), "revision": revision},
                doc! {"$inc": {"agent_command_admission_fence": 1_i64}},
            )
            .session(session)
            .await?;
        if !cas_matched_one(fenced.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }
}

// formal: core — Block a command whose evidence contradicts its ledger, and return every other refusal of the fold. | Rust | Bind the Agent and the lane that were folded. Also decided by agent_commands::reconciliation::rules::refusal_blocks. | agent_commands::reconciliation::rules::fold_reason
fn refused_fold(
    error: CommandLedgerError,
    rows: &ReconciledRows,
    (deferred, legacy, recorded_loss): (bool, bool, bool),
) -> Halt {
    if !refusal_blocks(refused_with(&error), false) {
        return error.into();
    }
    let reason = match fold_reason(deferred, legacy, recorded_loss) {
        FoldReason::Continuation => Reason::ContinuationFold,
        FoldReason::Evidence => Reason::EvidenceRead,
        FoldReason::Fold => Reason::InvalidFold,
    };
    Halt::block(reason, Some(&rows.agent_row), Some(&rows.lane_row))
}
