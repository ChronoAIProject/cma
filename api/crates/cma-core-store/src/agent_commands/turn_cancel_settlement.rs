//! Settle the turn that a pause or a Stop ended, on the caller's transaction.

use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{
    agent_io::{
        AdmittedAgentCommand, AgentResponseStatus, CommandClaim, CommandLedgerError,
        TargetedControlBinding,
    },
    lifecycle::{ActiveOpLease, MajorOpKind},
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, SandboxStatus,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    lane_records, queued_cancellation::rules::lane_covers_source, records,
    turn_cancel::TurnCancelEffects, unfinished_settlement::rules::lane_lease_ends, ApplyError,
};
use crate::{
    agent_log_codec::read_entry,
    agent_log_segments::{
        read_format,
        reads::{
            certified::{read_head, visit_range},
            LogRange,
        },
        TransactionLogError,
    },
    sandbox_storage::agent_records::read_agent,
    worktrees::rules::cas_matched_one,
    CoreStore,
};

#[doc(hidden)]
pub mod rules;

use rules::{
    agent_was_stopped, cutoff_is_retained, interrupted_message_holds, interruption_is_stored,
    pause_ends_turn, paused_message_step, stop_lease_ends, ClaimIdentity, PausedMessage,
    PausedMessageStep, TurnAgent, TurnCutoff,
};

// formal: no decision — Name the identity, conversation and runtime of one Agent.
fn turn_agent(agent: &Agent) -> TurnAgent<'_> {
    TurnAgent {
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        created_at: &agent.created_at,
        conversation: agent.conversation.conversation_id.as_deref(),
        generation: agent.conversation.runtime_generation,
    }
}

// formal: no decision — Name the four parts of one claim.
fn claim_identity(claim: &CommandClaim) -> ClaimIdentity<'_> {
    ClaimIdentity {
        agent: claim.agent_id.as_str(),
        command: claim.command_id.as_str(),
        holder: &claim.holder,
        fence: claim.fence,
    }
}

/// Require that the stored Agent is the one that ran the interrupted turn.
// formal: core — Refuse every Agent but the one whose turn ended at this cutoff. | Rust | Compare the Agent from before the interruption with the stored one; a mismatch is a stale claim. | agent_commands::turn_cancel_settlement::rules::agent_was_stopped
pub fn require_stopped_agent(
    stored: &Agent,
    previous: &Agent,
    cutoff: &AgentLogEntry,
) -> Result<(), CommandLedgerError> {
    let conversation = &stored.conversation;
    if !agent_was_stopped(
        turn_agent(stored),
        turn_agent(previous),
        conversation.active_turn.is_some(),
        conversation.last_seq,
        cutoff.seq,
    ) {
        return Err(CommandLedgerError::StaleClaim);
    }
    Ok(())
}

impl CoreStore {
    /// Settle the exact turn captured before a pause, after its interruption
    /// and the paused Agent have been staged in the caller's transaction.
    // formal: core — Settle the turn that a pause ended, with its message, lane and budget. | MongoDB driver, command ledger and budget | Require the cutoff, both fences, the pausing Sandbox, the paused Agent, the stored interruption and the turn budget in this order, and settle the budget last. Every refusal is passed forward. | agent_commands::turn_cancel_settlement::rules::pause_ends_turn
    pub async fn settle_paused_turn(
        &self,
        effects: &impl TurnCancelEffects,
        pause: &ActiveOpLease,
        (previous, agent_fence): (&Agent, u64),
        cutoff: &AgentLogEntry,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let AgentLogKind::TurnInterrupted { turn_sequence } = cutoff.kind else {
            return Err(CommandLedgerError::Invalid.into());
        };
        let conversation = &previous.conversation;
        let generation = conversation
            .runtime_generation
            .ok_or(CommandLedgerError::StaleClaim)?;
        let end = TurnCutoff {
            agent: cutoff.agent_id.as_str(),
            turn: turn_sequence,
            sequence: cutoff.seq,
        };
        if !pause_ends_turn(
            pause.op_kind == MajorOpKind::PauseSandbox,
            end,
            previous.id.as_str(),
            conversation.last_seq,
            conversation.active_turn,
        ) {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        self.require_paused_agent(effects, pause, (previous, agent_fence), cutoff, session)
            .await?;
        self.require_turn_budget(effects, previous, session).await?;
        let invalid = |_| CommandLedgerError::Invalid;
        let generation = signed(generation, "runtime generation").map_err(invalid)?;
        let turn = signed(turn_sequence, "turn sequence").map_err(invalid)?;
        let proof = doc! {
            "op_id": &pause.op_id,
            "op_fence": signed(agent_fence, "Agent fence").map_err(invalid)?,
            "pause_fence": signed(pause.op_fence, "pause fence").map_err(invalid)?,
            "event_cursor": signed(cutoff.seq, "turn cutoff").map_err(invalid)?,
            "runtime_generation": generation,
            "turn_sequence": turn,
            "at": &cutoff.appended_at,
        };
        self.settle_paused_message(effects, previous, (turn, generation), &proof, session)
            .await?;
        // Legacy turns can have a held turn budget without a command row.
        effects
            .settle_ended_turn(previous, &cutoff.appended_at, session)
            .await
    }

    // formal: no decision — Require both fences, the pausing Sandbox, the paused Agent and its stored interruption, and keep the first refusal.
    async fn require_paused_agent(
        &self,
        effects: &impl TurnCancelEffects,
        pause: &ActiveOpLease,
        (previous, agent_fence): (&Agent, u64),
        cutoff: &AgentLogEntry,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let stale = || ApplyError::from(CommandLedgerError::StaleClaim);
        if !effects
            .holds_sandbox_fence(&previous.sandbox_id, pause.op_fence, session)
            .await?
        {
            return Err(stale());
        }
        if !effects
            .holds_agent_fence(&previous.id, agent_fence, session)
            .await?
        {
            return Err(stale());
        }
        let pause_kind = record_bson(&pause.op_kind).map_err(|_| CommandLedgerError::Corrupt)?;
        self.sandboxes()
            .find_one(doc! {
                "_id": previous.sandbox_id.as_str(), "status": SandboxStatus::Pausing.as_str(),
                "op_lease.op_id": &pause.op_id, "op_lease.op_kind": pause_kind,
            })
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await?
            .ok_or_else(stale)?;
        let row = self
            .agents()
            .find_one(doc! {"_id": previous.id.as_str(), "status": AgentStatus::Paused.as_str()})
            .session(&mut *session)
            .await?
            .ok_or_else(stale)?;
        let paused = read_agent(&row, effects.agent_row_repairs())
            .map_err(|_| CommandLedgerError::Corrupt)?;
        require_stopped_agent(&paused, previous, cutoff)?;
        self.require_interrupt_event(effects, &row, cutoff, (session, false))
            .await
    }

    // formal: core — Interrupt the message of a paused turn, or confirm that it was interrupted by this pause. | MongoDB driver and command ledger | Refuse a second message before the first one is decoded, and write the lane only when it loses the lease of this message. Any count other than one match of the lane is a conflict. Also decided by agent_commands::queued_cancellation::rules::lane_covers_source, agent_commands::unfinished_settlement::rules::lane_lease_ends, worktrees::rules::cas_matched_one. | agent_commands::turn_cancel_settlement::rules::paused_message_step
    async fn settle_paused_message(
        &self,
        effects: &impl TurnCancelEffects,
        previous: &Agent,
        (turn, generation): (i64, i64),
        proof: &Document,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let (id, last_seq) = (previous.id.as_str(), previous.conversation.last_seq);
        let mut rows = self
            .command_rows()
            .find(doc! {
                "agent_id": id,
                "record.receipt.envelope.command.type": "message",
                "record.work.dispatch.turn_sequence": turn,
                "record.work.dispatch.runtime_generation": generation,
            })
            .limit(2)
            .session(&mut *session)
            .await?;
        let first = rows.next(&mut *session).await.transpose()?;
        let several = rows.next(&mut *session).await.transpose()?.is_some();
        if paused_message_step(several, None, last_seq) == PausedMessageStep::Conflict {
            return Err(CommandLedgerError::Conflict.into());
        }
        let Some(row) = first else {
            return Ok(());
        };
        let mut command = records::read(&row)?;
        let message = PausedMessage {
            ended: command.status.is_terminal(),
            same_interruption: row.get_document("interruption").ok() == Some(proof),
            dispatched_at: command
                .work
                .dispatch
                .as_ref()
                .map(|dispatch| dispatch.operation_sequence),
        };
        match paused_message_step(several, Some(message), last_seq) {
            PausedMessageStep::Confirm | PausedMessageStep::Without => return Ok(()),
            PausedMessageStep::Conflict => return Err(CommandLedgerError::Conflict.into()),
            PausedMessageStep::Interrupt => {}
        }
        let lane = self
            .command_lanes()
            .find_one(doc! {"_id": id})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        let mut lane = lane_records::read(&lane, id)?;
        if !lane_covers_source(lane.last_order, command.receipt.agent_order) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        self.interrupt_and_release(effects, &mut command, proof, session)
            .await?;
        let held_for = lane.lease.as_ref().map(|lease| &lease.claim.command_id);
        if !lane_lease_ends(
            held_for.map(|id| id.as_str()),
            command.receipt.envelope.command_id.as_str(),
        ) {
            return Ok(());
        }
        lane.lease = None;
        let updated = self
            .command_lanes()
            .update_one(
                doc! {"_id": id},
                doc! {"$set": lane_records::fields(&lane)?},
            )
            .session(session)
            .await?;
        if !cas_matched_one(updated.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    /// End a Stop and release its lane.
    // formal: core — Write an ended Stop under its revision and release the lane that it still holds. | MongoDB driver and command ledger | A Stop that was never sent cannot end; the lane is written with the command. | agent_commands::turn_cancel_settlement::rules::stop_lease_ends
    pub(super) async fn write_ended_stop(
        &self,
        effects: &impl TurnCancelEffects,
        control: &mut AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let Some(dispatch) = &control.work.dispatch else {
            return Err(CommandLedgerError::StaleClaim.into());
        };
        let id = control.receipt.envelope.agent_id.as_str();
        let row = self
            .command_lanes()
            .find_one(doc! {"_id": id})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        let mut lane = lane_records::read(&row, id)?;
        let held = lane
            .lease
            .as_ref()
            .map(|lease| claim_identity(&lease.claim));
        if stop_lease_ends(held, claim_identity(&dispatch.claim)) {
            lane.lease = None;
        }
        let revision = control.revision;
        control.revision = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
        control.work.lease = None;
        self.write_command_and_lane(effects, control, revision, &lane, session)
            .await
    }

    /// Interrupt the message, complete its Stop and store one outcome for both.
    // formal: core — Write the outcome of a Stop once, after its message and its own end. | MongoDB driver and command ledger | Interrupt the message first, then end the Stop. An outcome that is stored already is a conflict. | worktrees::rules::cas_matched_one
    pub async fn write_cancel_outcome(
        &self,
        effects: &impl TurnCancelEffects,
        control: &mut AdmittedAgentCommand,
        response: &mut AdmittedAgentCommand,
        proof: Document,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        self.interrupt_and_release(effects, response, &proof, session)
            .await?;
        control.status = AgentResponseStatus::Completed;
        self.write_ended_stop(effects, control, session).await?;
        let updated = self
            .command_rows()
            .update_one(
                doc! {"_id": control.receipt.envelope.command_id.as_str(), "turn_cancel_outcome": {"$exists": false}},
                doc! {"$set": {"turn_cancel_outcome": proof}},
            )
            .session(session)
            .await?;
        if !cas_matched_one(updated.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    /// Check the outcome of a completed Stop against the message that it
    /// interrupted and the log of its Agent. Without a session all reads use
    /// one snapshot of their own.
    // formal: core — Require that the message, the Agent and the log still agree with a stored outcome. | MongoDB driver and Layer 2 target contract | Read the message, then the Agent, then the log entry. Every mismatch is corruption, and a driver failure keeps its error. Also decided by agent_commands::turn_cancel_settlement::rules::cutoff_is_retained. | agent_commands::turn_cancel_settlement::rules::interrupted_message_holds
    pub async fn require_retained_cutoff(
        &self,
        effects: &impl TurnCancelEffects,
        control: &AdmittedAgentCommand,
        binding: &TargetedControlBinding,
        outcome: &Document,
        session: Option<&mut ClientSession>,
    ) -> Result<(), ApplyError> {
        let mut own_session;
        let snapshot = session.is_none();
        let session = match session {
            Some(session) => session,
            None => {
                own_session = effects
                    .agent_logs()
                    .client
                    .start_session()
                    .snapshot(true)
                    .await?;
                &mut own_session
            }
        };
        let corrupt = || ApplyError::from(CommandLedgerError::Corrupt);
        let number = |field| {
            let value = outcome.get_i64(field).ok();
            value.and_then(|value| u64::try_from(value).ok())
        };
        let row = self
            .command_rows()
            .find_one(doc! {"_id": binding.response_command_id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or_else(corrupt)?;
        let message = records::read(&row)?;
        binding.validate_response(control, &message)?;
        if !interrupted_message_holds(
            row.get_str("status").ok() == Some(records::INTERRUPTED),
            row.get_document("interruption").ok() == Some(outcome),
            message
                .work
                .dispatch
                .as_ref()
                .map(|dispatch| dispatch.runtime_generation),
            number("runtime_generation"),
        ) {
            return Err(corrupt());
        }
        let agent_id = &control.receipt.envelope.agent_id;
        let agent_row = self
            .agents()
            .find_one(doc! {"_id": agent_id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or_else(corrupt)?;
        let agent = read_agent(&agent_row, effects.agent_row_repairs()).map_err(|_| corrupt())?;
        let cutoff = AgentLogEntry {
            agent_id: agent_id.clone(),
            seq: number("event_cursor").ok_or_else(corrupt)?,
            appended_at: outcome.get_str("at").map_err(|_| corrupt())?.into(),
            kind: AgentLogKind::TurnInterrupted {
                turn_sequence: binding.turn_sequence,
            },
        };
        if !cutoff_is_retained(
            &agent.created_at,
            &binding.agent_created_at,
            agent.conversation.last_seq,
            cutoff.seq,
        ) {
            return Err(corrupt());
        }
        self.require_interrupt_event(effects, &agent_row, &cutoff, (session, snapshot))
            .await
            .map_err(|error| match error {
                ApplyError::Domain(_) => corrupt(),
                error => error,
            })
    }

    /// Require the interruption in the log of this Agent, in either log form.
    // formal: core — Require exactly this interruption at its place in the stored log. | MongoDB driver and Agent log | Read one entry of the certified log, or the single row of an older log. An absent or different entry is a conflict. | agent_commands::turn_cancel_settlement::rules::interruption_is_stored
    pub async fn require_interrupt_event(
        &self,
        effects: &impl TurnCancelEffects,
        agent: &Document,
        cutoff: &AgentLogEntry,
        (session, snapshot): (&mut ClientSession, bool),
    ) -> Result<(), ApplyError> {
        let logs = effects.agent_logs();
        let segmented = read_format(agent)
            .map_err(|_| CommandLedgerError::Corrupt)?
            .is_some();
        let found = if segmented {
            let head = read_head(logs, agent, session, snapshot)
                .await
                .map_err(log_error)?;
            let range = LogRange {
                after: cutoff.seq - 1,
                through: cutoff.seq,
                limit: 1,
            };
            let mut found = None;
            visit_range(logs, &head, range, session, snapshot, |entry| {
                found = Some(&entry == cutoff);
                Ok(())
            })
            .await
            .map_err(log_error)?;
            found
        } else {
            let sequence =
                signed(cutoff.seq, "turn cutoff").map_err(|_| CommandLedgerError::Invalid)?;
            let row = logs
                .agent_log
                .find_one(doc! {"agent_id": cutoff.agent_id.as_str(), "seq": sequence})
                .session(session)
                .await?;
            row.map(|row| read_entry(&row).map(|entry| &entry == cutoff))
                .transpose()
                .map_err(|_| CommandLedgerError::Corrupt)?
        };
        if !interruption_is_stored(found) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }
}

// formal: no decision — Keep a driver failure and report every other log refusal as corruption.
pub(super) fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(_) => CommandLedgerError::Corrupt.into(),
    }
}
