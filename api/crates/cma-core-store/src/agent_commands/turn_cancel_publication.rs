//! Settle a Stop from the turn end that was published on the caller's transaction.

use cma_kit_mongo::signed;
use layer2_core::sandbox::{
    agent_io::{
        AdmittedAgentCommand, AgentResponseStatus, CommandFailure, CommandFailureCode,
        CommandLedgerError,
    },
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind, AgentStatus,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    legacy_evidence::logged_delivery,
    reconciliation_park::{parked, stop_response_recheck},
    records,
    turn_cancel::{control_person, read_turn_cancel, TurnCancelEffects},
    ApplyError,
};
use crate::{agent_log_segments::conversation::ConversationReceipt, CoreStore};

#[doc(hidden)]
pub mod rules;

use rules::{
    entry_ends_turn, missed_stop_step, open_stop_holds, publication_closes_stop, stop_end,
    stop_is_eligible, stop_is_final, stopped_message_holds, LoggedDelivery, MissedStop, OpenStop,
    PublishedEnd, SentCommand, StopEnd,
};

struct InterruptDispatch<'a> {
    sequence: u64,
    turn: u64,
    generation: u64,
    fenced_at: &'a str,
}

// formal: no decision — Name the turn that this entry completed.
fn completed_turn(entry: &AgentLogEntry) -> Option<u64> {
    match entry.kind {
        AgentLogKind::TurnCompleted { turn_sequence } => Some(turn_sequence),
        _ => None,
    }
}

// formal: no decision — Name the turn that this entry interrupted or completed.
fn ended_turn(entry: &AgentLogEntry) -> Option<u64> {
    match entry.kind {
        AgentLogKind::TurnInterrupted { turn_sequence } => Some(turn_sequence),
        _ => completed_turn(entry),
    }
}

impl CoreStore {
    /// Called only for a fresh recorder or sealed stop in its ownership-fenced transaction.
    // formal: core — Settle the Stop whose turn this publication closed. | command ledger and Agent log entries | A publication that closes no Stop changes nothing. Take the first entry that ends the turn as the cutoff. Also decided by agent_commands::turn_cancel_publication::rules::entry_ends_turn, agent_commands::turn_cancel_publication::rules::stop_is_final. | agent_commands::turn_cancel_publication::rules::publication_closes_stop
    pub async fn settle_published_interrupt(
        &self,
        effects: &impl TurnCancelEffects,
        previous: &Agent,
        receipt: &ConversationReceipt,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let Some(operation) = &previous.conversation.operation else {
            return Ok(());
        };
        let turn = operation.turn_sequence;
        if !publication_closes_stop(PublishedEnd {
            ready: receipt.agent.status == AgentStatus::Ready,
            in_turn: receipt.agent.conversation.active_turn.is_some(),
            turn_before: previous.conversation.active_turn,
            generation_before: previous.conversation.runtime_generation,
            interrupt: operation.intent.kind() == AgentOperationKind::Interrupt,
            turn,
            generation: operation.runtime_generation,
        }) {
            return Ok(());
        }
        let Some(cutoff) = receipt
            .logs
            .iter()
            .find(|entry| entry_ends_turn(ended_turn(entry), turn))
        else {
            return Ok(());
        };
        let entries: Vec<LoggedDelivery<'_>> = receipt
            .logs
            .iter()
            .map(|entry| LoggedDelivery {
                sequence: entry.seq,
                delivery: logged_delivery(entry),
            })
            .collect();
        if !stop_is_final(
            completed_turn(cutoff),
            operation.state == AgentOperationDelivery::WriteConfirmed,
            &entries,
            operation.sequence,
            cutoff.seq,
        ) {
            return Ok(());
        }
        let dispatch = InterruptDispatch {
            sequence: operation.sequence,
            turn,
            generation: operation.runtime_generation,
            fenced_at: &operation.dispatch_fenced_at,
        };
        self.settle_interrupt(effects, previous, cutoff, dispatch, None, session)
            .await
            .map(|_| ())
    }

    /// Settle a Stop whose turn completed while its own end was missed.
    // formal: core — Settle the missed Stop from the completion of its own turn. | command ledger | A Stop that was never sent and any other cutoff are corruption. | agent_commands::turn_cancel_publication::rules::entry_ends_turn
    pub async fn recover_missed_interrupt(
        &self,
        effects: &impl TurnCancelEffects,
        agent: &Agent,
        cutoff: &AgentLogEntry,
        expected: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<Option<AdmittedAgentCommand>, ApplyError> {
        let dispatch = expected
            .work
            .dispatch
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        if !entry_ends_turn(completed_turn(cutoff), dispatch.turn_sequence) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        let dispatch = InterruptDispatch {
            sequence: dispatch.operation_sequence,
            turn: dispatch.turn_sequence,
            generation: dispatch.runtime_generation,
            fenced_at: &dispatch.fenced_at,
        };
        self.settle_interrupt(effects, agent, cutoff, dispatch, Some(expected), session)
            .await
    }

    // formal: core — Find the one open Stop of this dispatch and end it with its message. | MongoDB driver, command ledger and Layer 2 target contract | Check the Stop, then the message that it stopped. A Stop that does not fit is left unchanged, and an unreadable one is corruption. Also decided by agent_commands::turn_cancel_publication::rules::stop_is_eligible, agent_commands::turn_cancel_publication::rules::stopped_message_holds, agent_commands::turn_cancel_publication::rules::stop_end. | agent_commands::turn_cancel_publication::rules::open_stop_holds
    async fn settle_interrupt(
        &self,
        effects: &impl TurnCancelEffects,
        previous: &Agent,
        cutoff: &AgentLogEntry,
        operation: InterruptDispatch<'_>,
        expected: Option<&AdmittedAgentCommand>,
        session: &mut ClientSession,
    ) -> Result<Option<AdmittedAgentCommand>, ApplyError> {
        let turn = operation.turn;
        let stored = |value| i64::try_from(value).map_err(|_| CommandLedgerError::Corrupt);
        let mut candidates = self.command_rows().find(doc! {
            "agent_id": previous.id.as_str(),
            "record.receipt.envelope.command.type": "interrupt",
            "record.receipt.event_cursor": {"$gte": stored(turn)?, "$lt": stored(operation.sequence)?},
            "record.work.dispatch.operation_sequence": stored(operation.sequence)?,
            "record.work.dispatch.turn_sequence": stored(turn)?,
            "record.work.dispatch.runtime_generation": stored(operation.generation)?,
        }).limit(2).session(&mut *session).await?;
        let Some(row) = candidates.next(&mut *session).await.transpose()? else {
            return Ok(None);
        };
        let several = candidates.next(&mut *session).await.transpose()?.is_some();
        if !stop_is_eligible(
            several,
            expected.is_some(),
            parked(&row),
            stop_response_recheck(&row).is_some(),
        ) {
            return Ok(None);
        }
        let mut control = records::read(&row)?;
        let Some((binding, cancel)) = read_turn_cancel(&row, &control)? else {
            return Ok(None);
        };
        let dispatch = control
            .work
            .dispatch
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let observation = control.work.observation.as_ref();
        let stop = OpenStop {
            in_progress: control.status == AgentResponseStatus::InProgress,
            same_as_read: expected.map(|saved| saved == &control),
            person: control_person(&control),
            agent_created_at: &binding.agent_created_at,
            fenced_at: &dispatch.fenced_at,
            observed_at: observation.map(|seen| seen.event_cursor),
        };
        if !open_stop_holds(
            stop,
            previous.owner.as_str(),
            &previous.created_at,
            operation.fenced_at,
            cutoff.seq,
        ) {
            return Ok(None);
        }
        let mut response = self
            .read_command_in_session(&binding.response_command_id, session)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        binding.validate_response(&control, &response)?;
        let sent = response.work.dispatch.as_ref().map(|sent| SentCommand {
            generation: sent.runtime_generation,
            sequence: sent.operation_sequence,
        });
        if !stopped_message_holds(
            response.status.is_terminal(),
            response.status == AgentResponseStatus::Completed,
            expected.is_some(),
            sent,
            SentCommand {
                generation: operation.generation,
                sequence: operation.sequence,
            },
        ) {
            return Ok(None);
        }
        if stop_end(completed_turn(cutoff)) == StopEnd::Missed {
            self.fail_missed_stop(
                effects,
                &mut control,
                (previous, expected.is_some()),
                cutoff,
                session,
            )
            .await?;
            return Ok(Some(control));
        }
        let proof = cancel_proof(
            (cancel.operation_key, dispatch.claim.fence),
            cancel.runtime_generation,
            turn,
            cutoff,
        )?;
        self.write_cancel_outcome(effects, &mut control, &mut response, proof, session)
            .await?;
        Ok(Some(control))
    }

    // formal: core — End a Stop whose turn completed on its own, and leave the message and its budget alone. | MongoDB driver and command ledger | A lost parent is a conflict. | agent_commands::turn_cancel_publication::rules::missed_stop_step
    async fn fail_missed_stop(
        &self,
        effects: &impl TurnCancelEffects,
        control: &mut AdmittedAgentCommand,
        (agent, recovery): (&Agent, bool),
        cutoff: &AgentLogEntry,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        // The original response keeps its ordinary terminal and budget.
        control.status = AgentResponseStatus::Failed;
        control.work.failure = Some(CommandFailure {
            code: CommandFailureCode::TargetTurnChanged,
            at: cutoff.appended_at.clone(),
        });
        let mut step = missed_stop_step(recovery, None);
        if step == MissedStop::FenceParent {
            let held = self.fence_command_parent(Some(agent), session).await?;
            step = missed_stop_step(recovery, Some(held));
        }
        match step {
            MissedStop::Write => self.write_ended_stop(effects, control, session).await,
            MissedStop::Conflict | MissedStop::FenceParent => {
                Err(CommandLedgerError::Conflict.into())
            }
        }
    }
}

/// The evidence that a Stop and its message share.
// formal: no decision — Encode the cutoff with the operation that reached it; a number that MongoDB cannot hold is refused.
pub fn cancel_proof(
    (operation_key, fence): (&str, u64),
    generation: u64,
    turn_sequence: u64,
    cutoff: &AgentLogEntry,
) -> Result<Document, CommandLedgerError> {
    let invalid = |_| CommandLedgerError::Invalid;
    Ok(doc! {
        "op_id": operation_key,
        "op_fence": signed(fence, "interrupt fence").map_err(invalid)?,
        "event_cursor": signed(cutoff.seq, "turn cutoff").map_err(invalid)?,
        "runtime_generation": signed(generation, "cancel generation").map_err(|_| CommandLedgerError::Corrupt)?,
        "turn_sequence": signed(turn_sequence, "turn sequence").map_err(invalid)?,
        "at": &cutoff.appended_at,
    })
}
