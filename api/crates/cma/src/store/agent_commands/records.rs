use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck, GuardedWriteError};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentResponseStatus, CommandLedgerError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::super::sandbox_mongo::{
    read_record, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use super::{lane_records, ApplyError};

pub(in crate::store) use cma_core_store::command_records::UNFINISHED;
use cma_core_store::command_records::{LEGACY_RUNNING, RUNNING, WAITING_ACTION};

pub(super) use cma_core_store::command_records::{
    claimable_status_filter, dispatched_status_filter, integer, set_status,
    work_scan_status_filter, ADMITTED, INTERRUPTED, PENDING_STARTUP,
};

pub(super) fn guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(_) => ApplyError::Domain(CommandLedgerError::Corrupt),
    }
}

pub(in crate::store) fn document(
    record: &AdmittedAgentCommand,
) -> Result<Document, CommandLedgerError> {
    cma_core_store::command_records::document(record, DOCUMENT_SCHEMA_VERSION)
}

pub(in crate::store) fn read(value: &Document) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    cma_core_store::command_records::read(value, DOCUMENT_SCHEMA_VERSION)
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

pub struct Interrupted;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CommandSettlementCounts {
    pub admitted: u64,
    pub pending_startup: u64,
    pub queued: u64,
    pub running: u64,
}

impl CommandSettlementCounts {
    pub fn total(&self) -> u64 {
        self.admitted + self.pending_startup + self.queued + self.running
    }

    fn count(&mut self, row: &Document) -> Result<(), CommandLedgerError> {
        match row.get_str("status") {
            Ok(ADMITTED) => self.admitted += 1,
            Ok(PENDING_STARTUP) => self.pending_startup += 1,
            Ok("queued") => self.queued += 1,
            Ok(RUNNING | LEGACY_RUNNING | WAITING_ACTION) => self.running += 1,
            _ => return Err(CommandLedgerError::Corrupt),
        }
        Ok(())
    }
}

impl MongoSandboxStore {
    /// Settle this Agent's outstanding commands in the caller's transaction.
    /// The caller owns the lifecycle and output writes and commits the session.
    pub async fn settle_unfinished(
        &self,
        tx: &mut ClientSession,
        target: CommandSettlementTarget<'_>,
        cutoff: CommandCutoff<'_>,
        outcome: Interrupted,
    ) -> Result<u64, ApplyError> {
        Ok(self
            .settle_unfinished_by_status(tx, target, cutoff, outcome)
            .await?
            .total())
    }

    /// Report the prior status of each command staged for interruption.
    /// The caller must confirm the transaction before publishing the counts.
    pub async fn settle_unfinished_by_status(
        &self,
        tx: &mut ClientSession,
        target: CommandSettlementTarget<'_>,
        cutoff: CommandCutoff<'_>,
        _: Interrupted,
    ) -> Result<CommandSettlementCounts, ApplyError> {
        let agent = target.previous_agent;
        if layer2_core::seconds_from_rfc3339(cutoff.at).is_none()
            || cutoff.event_cursor < agent.conversation.last_seq
            || (agent.conversation.active_turn.is_some()
                && cutoff.event_cursor == agent.conversation.last_seq)
        {
            return Err(CommandLedgerError::Invalid.into());
        }
        let fence = check_fence(&self.agents, tx, agent.id.as_str(), target.op_fence)
            .await
            .map_err(guard_error)?;
        if fence != FenceCheck::Current {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        let current_row = self
            .agents
            .find_one(doc! { "_id": agent.id.as_str() })
            .session(&mut *tx)
            .await?
            .ok_or(CommandLedgerError::StaleClaim)?;
        lane_records::require_destructive_settlement(&current_row, target.op_id)?;
        let current = super::super::agents::read_agent(&current_row)
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if current.owner != agent.owner
            || current.sandbox_id != agent.sandbox_id
            || current.created_at != agent.created_at
            || current.conversation.last_seq != cutoff.event_cursor
            || current.conversation.active_turn.is_some()
        {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        require_interrupted_turn_budget(self, agent, tx).await?;
        let mut rows = self
            .agent_commands
            .find(doc! { "agent_id": agent.id.as_str(), "status": { "$in": UNFINISHED } })
            .sort(doc! { "agent_order": 1 })
            .session(&mut *tx)
            .await?;
        let mut commands = Vec::new();
        let mut counts = CommandSettlementCounts::default();
        while let Some(row) = rows.next(&mut *tx).await {
            let row = row?;
            let command = read(&row)?;
            if command.receipt.event_cursor > cutoff.event_cursor
                || command
                    .work
                    .dispatch
                    .as_ref()
                    .is_some_and(|dispatch| dispatch.operation_sequence > cutoff.event_cursor)
            {
                return Err(CommandLedgerError::Conflict.into());
            }
            counts.count(&row)?;
            commands.push(command);
        }
        // A terminal first-command receipt is absent from UNFINISHED. It
        // still has to agree with the turn this transaction just sealed.
        if agent.conversation.active_turn.is_some()
            && agent
                .conversation
                .first_message
                .as_ref()
                .is_some_and(|first| first.turn_sequence == agent.conversation.active_turn)
            && current
                .conversation
                .first_message
                .as_ref()
                .is_some_and(|first| {
                    first.state == layer2_core::sandbox::FirstMessageDelivery::Failed
                })
        {
            super::reconcile::settle_bound_interruption(self, agent, &commands, tx).await?;
        }
        if !commands.is_empty() {
            let lane = self
                .agent_command_orders
                .find_one(doc! { "_id": agent.id.as_str() })
                .session(&mut *tx)
                .await?
                .ok_or(CommandLedgerError::Corrupt)?;
            let mut lane = lane_records::read(&lane, agent.id.as_str())?;
            let evidence = doc! {
                "op_id": target.op_id,
                "op_fence": signed(target.op_fence, "settlement fence").map_err(|_| CommandLedgerError::Invalid)?,
                "event_cursor": signed(cutoff.event_cursor, "output cutoff").map_err(|_| CommandLedgerError::Invalid)?,
                "turn_sequence": agent.conversation.active_turn
                    .map(|sequence| signed(sequence, "interrupted turn"))
                    .transpose()
                    .map_err(|_| CommandLedgerError::Invalid)?,
                "runtime_generation": agent.conversation.runtime_generation
                    .map(|generation| signed(generation, "interrupted runtime generation"))
                    .transpose()
                    .map_err(|_| CommandLedgerError::Invalid)?,
                "at": cutoff.at,
            };
            for command in &mut commands {
                if command.receipt.agent_order > lane.last_order {
                    return Err(CommandLedgerError::Corrupt.into());
                }
                if lane.lease.as_ref().is_some_and(|lease| {
                    lease.claim.command_id == command.receipt.envelope.command_id
                }) {
                    lane.lease = None;
                }
                interrupt(self, command, &evidence, tx).await?;
            }
            let result = self
                .agent_command_orders
                .update_one(
                    doc! { "_id": agent.id.as_str() },
                    doc! { "$set": lane_records::fields(&lane)? },
                )
                .session(&mut *tx)
                .await?;
            if result.matched_count != 1 {
                return Err(CommandLedgerError::Conflict.into());
            }
        }
        // A dispatched model reservation follows the turn, including turns
        // created before the common command ledger was introduced.
        super::super::budget::settle_owner_stop(self, agent, cutoff.at, tx).await?;
        tracing::debug!(
            agent_id = %agent.id.as_str(),
            op_fence = target.op_fence,
            event_cursor = cutoff.event_cursor,
            commands = commands.len(),
            "Staged unfinished command settlement"
        );
        Ok(counts)
    }
}

pub(super) async fn require_interrupted_turn_budget(
    store: &MongoSandboxStore,
    agent: &Agent,
    tx: &mut ClientSession,
) -> Result<(), ApplyError> {
    let Some(turn) = agent.conversation.active_turn else {
        return Ok(());
    };
    let Some(row) = crate::store::stale_turns::find_with_proof_budget(
        &store.model_budget,
        doc! {"_id": super::super::budget::turn_key(agent, turn)},
        tx,
        false,
    )
    .await?
    else {
        return Ok(());
    };
    #[derive(serde::Deserialize)]
    struct TurnBudgetLineage {
        owner: layer2_core::SubjectId,
        agent_id: layer2_core::AgentId,
        turn_sequence: Option<u64>,
        runtime_generation: Option<u64>,
    }
    let lineage: TurnBudgetLineage = read_record(&row).map_err(|_| CommandLedgerError::Corrupt)?;
    if lineage.owner != agent.owner
        || lineage.agent_id != agent.id
        || lineage.turn_sequence != Some(turn)
        || lineage.runtime_generation != agent.conversation.runtime_generation
    {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    Ok(())
}

pub(super) async fn interrupt(
    store: &MongoSandboxStore,
    command: &mut AdmittedAgentCommand,
    evidence: &Document,
    tx: &mut ClientSession,
) -> Result<(), ApplyError> {
    let revision =
        signed(command.revision, "command revision").map_err(|_| CommandLedgerError::Corrupt)?;
    command.revision = command
        .revision
        .checked_add(1)
        .ok_or(CommandLedgerError::Corrupt)?;
    command.status = AgentResponseStatus::Cancelled;
    command.work.lease = None;
    command.work.failure = None;
    let mut fields = document(command)?;
    fields.remove("_id");
    set_status(&mut fields, INTERRUPTED)?;
    fields.insert("interruption", evidence.clone());
    let result = store
        .agent_commands
        .update_one(
            doc! {
                "_id": command.receipt.envelope.command_id.as_str(),
                "revision": revision,
                "status": { "$in": UNFINISHED },
                "channel_history_seal": { "$exists": false },
            },
            doc! { "$set": fields, "$unset": { "model_budget_failure": "", "admission_capacity_failure": "" } },
        )
        .session(&mut *tx)
        .await?;
    if result.matched_count != 1 {
        return Err(CommandLedgerError::Conflict.into());
    }
    super::super::budget::release_unexecuted(store, command, tx).await?;
    Ok(())
}
