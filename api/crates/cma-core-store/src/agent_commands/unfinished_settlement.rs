//! Settle the unfinished commands of an interrupted Agent on the caller's transaction.

use std::future::Future;

use cma_kit_mongo::{read_record, signed};
use layer2_core::{
    ids::AgentId,
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandLedgerError},
        Agent, FirstMessageDelivery,
    },
    seconds_from_rfc3339, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    lane_records, queued_cancellation::rules::lane_covers_source, records,
    worker_writes::CommandWriteEffects, ApplyError,
};
use crate::{
    sandbox_storage::agent_records::read_agent, worktrees::rules::cas_matched_one, CoreStore,
    DOCUMENT_SCHEMA_VERSION,
};

#[doc(hidden)]
pub mod rules;

use rules::{
    agent_is_settled, budget_names_turn, command_is_inside_cutoff, cutoff_is_valid,
    first_message_was_interrupted, lane_lease_ends, unfinished_kind, AgentIdentity, BudgetedTurn,
    UnfinishedKind,
};

/// Steps of a settlement whose owners are outside this crate. Every one runs
/// on the caller's transaction.
pub trait CommandSettlementEffects: CommandWriteEffects {
    /// Whether the Agent row still holds exactly this lifecycle fence.
    fn holds_agent_fence<'a>(
        &'a self,
        agent: &'a AgentId,
        fence: u64,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<bool, ApplyError>> + Send + 'a;

    /// The model budget row of one turn.
    fn turn_budget_row<'a>(
        &'a self,
        agent: &'a Agent,
        turn: u64,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<Document>, ApplyError>> + Send + 'a;

    /// The model budget row under one key.
    fn budget_row<'a>(
        &'a self,
        key: &'a str,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<Document>, ApplyError>> + Send + 'a;

    /// Release the reservation of an ended command that never ran, and keep
    /// the budget's own refusal.
    fn release_ended_budget<'a>(
        &'a self,
        command: &'a AdmittedAgentCommand,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(), ApplyError>> + Send + 'a;

    /// Settle the receipt of a first message whose turn was interrupted.
    fn settle_bound_interruption<'a>(
        &'a self,
        agent: &'a Agent,
        pending: &'a [AdmittedAgentCommand],
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(), ApplyError>> + Send + 'a;

    /// Settle the reservation of the turn that the owner ended.
    fn settle_ended_turn<'a>(
        &'a self,
        agent: &'a Agent,
        at: &'a str,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(), ApplyError>> + Send + 'a;
}

/// The caller captures the Agent before preemption, then writes its new
/// lifecycle fence and terminal turn evidence in the same transaction.
pub struct CommandSettlementTarget<'a> {
    pub previous_agent: &'a Agent,
    pub op_id: &'a str,
    pub op_fence: u64,
}

pub struct CommandCutoff<'a> {
    pub event_cursor: u64,
    pub at: &'a str,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CommandSettlementCounts {
    pub admitted: u64,
    pub pending_startup: u64,
    pub queued: u64,
    pub running: u64,
}

impl CommandSettlementCounts {
    // formal: no decision — Add the four counts.
    pub fn total(&self) -> u64 {
        self.admitted + self.pending_startup + self.queued + self.running
    }

    // formal: core — Count one stored command under the heading of its status. | BSON Document | Read the status text; a missing or unknown one is corruption. | agent_commands::unfinished_settlement::rules::unfinished_kind
    fn count(&mut self, row: &Document) -> Result<(), CommandLedgerError> {
        let kind = row.get_str("status").ok().and_then(unfinished_kind);
        *match kind.ok_or(CommandLedgerError::Corrupt)? {
            UnfinishedKind::Admitted => &mut self.admitted,
            UnfinishedKind::PendingStartup => &mut self.pending_startup,
            UnfinishedKind::Queued => &mut self.queued,
            UnfinishedKind::Running => &mut self.running,
        } += 1;
        Ok(())
    }
}

impl CoreStore {
    /// Settle this Agent's outstanding commands and report the prior status of
    /// each. The caller owns the lifecycle and output writes, commits the
    /// session and must confirm it before publishing the counts.
    // formal: core — Settle every unfinished command, the lane and the turn budget of an Agent whose new fence and interrupted history are written. | MongoDB driver and command ledger | Require the cutoff, the fence, the destructive lease, the stored Agent and its turn budget in this order before any command is read, then write the commands, the lane and the turn budget. Every refusal is passed forward. Also decided by agent_commands::unfinished_settlement::rules::cutoff_is_valid, agent_commands::unfinished_settlement::rules::first_message_was_interrupted. | agent_commands::unfinished_settlement::rules::agent_is_settled
    pub async fn settle_unfinished_commands(
        &self,
        effects: &impl CommandSettlementEffects,
        target: CommandSettlementTarget<'_>,
        cutoff: CommandCutoff<'_>,
        session: &mut ClientSession,
    ) -> Result<CommandSettlementCounts, ApplyError> {
        let agent = target.previous_agent;
        let turn = agent.conversation.active_turn;
        if !cutoff_is_valid(
            seconds_from_rfc3339(cutoff.at).is_some(),
            cutoff.event_cursor,
            agent.conversation.last_seq,
            turn.is_some(),
        ) {
            return Err(CommandLedgerError::Invalid.into());
        }
        if !effects
            .holds_agent_fence(&agent.id, target.op_fence, session)
            .await?
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let row = self
            .agents()
            .find_one(doc! { "_id": agent.id.as_str() })
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        lane_records::require_destructive_settlement(&row, target.op_id)?;
        let current = read_agent(&row, effects.agent_row_repairs())
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if !agent_is_settled(
            identity(&current),
            identity(agent),
            current.conversation.last_seq,
            cutoff.event_cursor,
            current.conversation.active_turn.is_some(),
        ) {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        self.require_turn_budget(effects, agent, session).await?;
        let (mut commands, counts) = self
            .unfinished_commands(&agent.id, cutoff.event_cursor, session)
            .await?;
        // A terminal first-command receipt is absent from UNFINISHED. It
        // still has to agree with the turn this transaction just sealed.
        let first = agent.conversation.first_message.as_ref();
        if first_message_was_interrupted(
            turn,
            first.and_then(|first| first.turn_sequence),
            matches!(
                &current.conversation.first_message,
                Some(first) if first.state == FirstMessageDelivery::Failed
            ),
        ) {
            effects
                .settle_bound_interruption(agent, &commands, session)
                .await?;
        }
        if !commands.is_empty() {
            let evidence = interruption_evidence(
                agent,
                (target.op_id, target.op_fence),
                cutoff.event_cursor,
                cutoff.at,
            )?;
            self.interrupt_unfinished(effects, &agent.id, &mut commands, &evidence, session)
                .await?;
        }
        // A dispatched model reservation follows the turn, including turns
        // created before the common command ledger was introduced.
        effects.settle_ended_turn(agent, cutoff.at, session).await?;
        tracing::debug!(
            agent_id = %agent.id.as_str(),
            op_fence = target.op_fence,
            event_cursor = cutoff.event_cursor,
            commands = commands.len(),
            "Staged unfinished command settlement"
        );
        Ok(counts)
    }

    // formal: core — Read the unfinished commands in lane order and refuse one from after the cutoff. | MongoDB driver and command ledger | Decode, compare and count each row before the next one is read. | agent_commands::unfinished_settlement::rules::command_is_inside_cutoff
    async fn unfinished_commands(
        &self,
        agent: &AgentId,
        cutoff: u64,
        session: &mut ClientSession,
    ) -> Result<(Vec<AdmittedAgentCommand>, CommandSettlementCounts), ApplyError> {
        let mut rows = self
            .command_rows()
            .find(doc! { "agent_id": agent.as_str(), "status": { "$in": records::UNFINISHED } })
            .sort(doc! { "agent_order": 1 })
            .session(&mut *session)
            .await?;
        let mut commands = Vec::new();
        let mut counts = CommandSettlementCounts::default();
        while let Some(row) = rows.next(&mut *session).await {
            let row = row?;
            let command = records::read(&row)?;
            let dispatched = command.work.dispatch.as_ref();
            if !command_is_inside_cutoff(
                command.receipt.event_cursor,
                dispatched.map(|dispatch| dispatch.operation_sequence),
                cutoff,
            ) {
                return Err(CommandLedgerError::Conflict.into());
            }
            counts.count(&row)?;
            commands.push(command);
        }
        Ok((commands, counts))
    }

    // formal: core — Interrupt every command of one lane, end the lease of an interrupted one and write the lane once. | MongoDB driver and command ledger | Require that the lane gave out the order of each command before it is written. Any count other than one match of the lane is a conflict. Also decided by agent_commands::queued_cancellation::rules::lane_covers_source, worktrees::rules::cas_matched_one. | agent_commands::unfinished_settlement::rules::lane_lease_ends
    async fn interrupt_unfinished(
        &self,
        effects: &impl CommandSettlementEffects,
        agent: &AgentId,
        commands: &mut [AdmittedAgentCommand],
        evidence: &Document,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let row = self
            .command_lanes()
            .find_one(doc! { "_id": agent.as_str() })
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        let mut lane = lane_records::read(&row, agent.as_str())?;
        for command in commands {
            if !lane_covers_source(lane.last_order, command.receipt.agent_order) {
                return Err(CommandLedgerError::Corrupt.into());
            }
            let held_for = lane.lease.as_ref().map(|lease| &lease.claim.command_id);
            if lane_lease_ends(
                held_for.map(|id| id.as_str()),
                command.receipt.envelope.command_id.as_str(),
            ) {
                lane.lease = None;
            }
            self.interrupt_and_release(effects, command, evidence, session)
                .await?;
        }
        let result = self
            .command_lanes()
            .update_one(
                doc! { "_id": agent.as_str() },
                doc! { "$set": lane_records::fields(&lane)? },
            )
            .session(session)
            .await?;
        if !cas_matched_one(result.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: no decision — Interrupt one command, then release its unused reservation, and keep the first error.
    pub async fn interrupt_and_release(
        &self,
        effects: &impl CommandSettlementEffects,
        command: &mut AdmittedAgentCommand,
        evidence: &Document,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        self.interrupt_command_in_session(command, evidence, session)
            .await?;
        effects.release_ended_budget(command, session).await
    }

    // formal: no decision — Require the budget of the running turn when the Agent has one and the budget has a row.
    pub async fn require_turn_budget(
        &self,
        effects: &impl CommandSettlementEffects,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let Some(turn) = agent.conversation.active_turn else {
            return Ok(());
        };
        match effects.turn_budget_row(agent, turn, session).await? {
            Some(row) => Ok(require_budgeted_turn(agent, turn, &row)?),
            None => Ok(()),
        }
    }
}

// formal: core — Require that one stored budget row belongs to the interrupted turn. | BSON Document and Serde | Decode the four identity fields; an unreadable row is corruption and a foreign one a stale claim. | agent_commands::unfinished_settlement::rules::budget_names_turn
pub fn require_budgeted_turn(
    agent: &Agent,
    turn: u64,
    row: &Document,
) -> Result<(), CommandLedgerError> {
    #[derive(serde::Deserialize)]
    struct TurnBudgetLineage {
        owner: SubjectId,
        agent_id: AgentId,
        turn_sequence: Option<u64>,
        runtime_generation: Option<u64>,
    }
    let stored: TurnBudgetLineage =
        read_record(row, DOCUMENT_SCHEMA_VERSION).map_err(|_| CommandLedgerError::Corrupt)?;
    if !budget_names_turn(
        BudgetedTurn {
            owner: stored.owner.as_str(),
            agent: stored.agent_id.as_str(),
            turn: stored.turn_sequence,
            generation: stored.runtime_generation,
        },
        BudgetedTurn {
            owner: agent.owner.as_str(),
            agent: agent.id.as_str(),
            turn: Some(turn),
            generation: agent.conversation.runtime_generation,
        },
    ) {
        return Err(CommandLedgerError::StaleClaim);
    }
    Ok(())
}

// formal: no decision — Write the operation, its fence and the interrupted turn as evidence; a number that MongoDB cannot hold is invalid.
pub fn interruption_evidence(
    agent: &Agent,
    (op_id, op_fence): (&str, u64),
    event_cursor: u64,
    at: &str,
) -> Result<Document, CommandLedgerError> {
    let number =
        |value: u64, field: &str| signed(value, field).map_err(|_| CommandLedgerError::Invalid);
    let optional =
        |value: Option<u64>, field: &str| value.map(|value| number(value, field)).transpose();
    Ok(doc! {
        "op_id": op_id,
        "op_fence": number(op_fence, "settlement fence")?,
        "event_cursor": number(event_cursor, "output cutoff")?,
        "turn_sequence": optional(agent.conversation.active_turn, "interrupted turn")?,
        "runtime_generation": optional(
            agent.conversation.runtime_generation,
            "interrupted runtime generation",
        )?,
        "at": at,
    })
}

// formal: no decision — Project the identity of one Agent.
fn identity(agent: &Agent) -> AgentIdentity<'_> {
    AgentIdentity {
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        created_at: &agent.created_at,
    }
}
