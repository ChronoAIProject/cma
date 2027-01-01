//! Settle the unfinished commands of many retired Agents in one set of writes.

use std::collections::{BTreeMap, HashMap};

use layer2_core::{
    ids::AgentId,
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandLedgerError},
        Agent,
    },
    seconds_from_rfc3339,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Namespace,
};

use super::{
    lane_records,
    ledger::interruption_write,
    queued_cancellation::rules::lane_covers_source,
    records,
    unfinished_settlement::{
        interruption_evidence, require_budgeted_turn,
        rules::{command_is_inside_cutoff, lane_lease_ends},
        CommandSettlementEffects,
    },
    ApplyError,
};
use crate::CoreStore;

#[doc(hidden)]
pub mod rules;

use rules::{budget_may_exist, reservation_is_released, retirement_is_valid};

/// Steps of a batched settlement whose owners are outside this crate.
pub trait BatchSettlementEffects: CommandSettlementEffects {
    /// The key of the row that holds the model budget of one turn.
    fn turn_budget_key(&self, agent: &Agent, turn: u64) -> String;
}

/// The writes that the caller sends together in its transaction.
pub trait InterruptionBatch: Send {
    /// Plan one update that must match exactly one command row or lane.
    fn update_one(&mut self, rows: Namespace, filter: Document, update: Document);
}

/// One retired Agent, as it was before its retirement.
pub struct RetiredAgentSettlement<'a> {
    pub previous_agent: &'a Agent,
    pub op_id: &'a str,
    pub op_fence: u64,
    pub event_cursor: u64,
}

/// Rows that the caller has read for all Agents of the batch in this transaction.
pub struct PrefetchedSettlement {
    pub unfinished_commands: Vec<Document>,
    pub command_orders: HashMap<String, Document>,
    pub model_budgets: HashMap<String, Document>,
}

/// The budgets that are settled after the writes of the batch.
#[derive(Default)]
pub struct PlannedBudgetSettlements {
    unexecuted_commands: Vec<AdmittedAgentCommand>,
    active_turn_agent_indices: Vec<usize>,
}

/// The collections of the command rows and of the lanes.
#[doc(hidden)]
pub struct CommandNamespaces {
    pub commands: Namespace,
    pub lanes: Namespace,
}

type Commands = BTreeMap<AgentId, Vec<AdmittedAgentCommand>>;
type Targets<'a> = HashMap<&'a str, &'a RetiredAgentSettlement<'a>>;

impl CoreStore {
    /// Plan the interruption of every unfinished command and of its lane for a
    /// batch of retired Agents onto `batch`. Rows that were read before are used
    /// as they are, and nothing is read again.
    // formal: core — Plan the end of every unfinished command of many retired Agents. | MongoDB driver and command ledger | Without an Agent nothing is read. Check every Agent and its turn budget before any command is read, every command before any lane is read, and only then plan a write. Every refusal is passed forward. Also decided by agent_commands::batch_settlement::rules::budget_may_exist. | agent_commands::batch_settlement::rules::retirement_is_valid
    pub async fn plan_retired_settlements(
        &self,
        effects: &impl BatchSettlementEffects,
        agents: &[RetiredAgentSettlement<'_>],
        at: &str,
        prefetched: Option<PrefetchedSettlement>,
        batch: &mut impl InterruptionBatch,
        session: &mut ClientSession,
    ) -> Result<PlannedBudgetSettlements, ApplyError> {
        if agents.is_empty() {
            return Ok(PlannedBudgetSettlements::default());
        }
        let (rows, lanes, budgets) = match prefetched {
            Some(read) => (
                Some(read.unfinished_commands),
                Some(read.command_orders),
                Some(read.model_budgets),
            ),
            None => (None, None, None),
        };
        let mut targets = Targets::with_capacity(agents.len());
        let mut active_turn_agent_indices = Vec::new();
        for (index, target) in agents.iter().enumerate() {
            let agent = target.previous_agent;
            let turn = agent.conversation.active_turn;
            if !retirement_is_valid(
                !target.op_id.is_empty(),
                seconds_from_rfc3339(at).is_some(),
                target.event_cursor,
                agent.conversation.last_seq,
                turn.is_some(),
            ) {
                return Err(CommandLedgerError::Invalid.into());
            }
            if let Some(turn) = turn {
                let read = budgets
                    .as_ref()
                    .map(|rows| rows.get(&effects.turn_budget_key(agent, turn)));
                match read {
                    Some(Some(row)) => require_budgeted_turn(agent, turn, row)?,
                    Some(None) => {}
                    None => self.require_turn_budget(effects, agent, session).await?,
                }
                if budget_may_exist(read.map(|row| row.is_some())) {
                    active_turn_agent_indices.push(index);
                }
            }
            targets.insert(agent.id.as_str(), target);
        }
        let rows = match rows {
            Some(rows) => rows,
            None => self.unfinished_rows(agents, session).await?,
        };
        let commands = commands_by_agent(rows, &targets)?;
        let lanes = match lanes {
            Some(lanes) => lanes,
            None => self.lanes_of(&commands, session).await?,
        };
        let namespaces = CommandNamespaces {
            commands: self.command_rows().namespace(),
            lanes: self.command_lanes().namespace(),
        };
        let unexecuted_commands =
            stage_interruptions(commands, lanes, (&targets, at), budgets, &namespaces, batch)?;
        tracing::debug!(
            agents = agents.len(),
            "Planned batched unfinished command settlement for retirement"
        );
        Ok(PlannedBudgetSettlements {
            unexecuted_commands,
            active_turn_agent_indices,
        })
    }

    /// Settle the budgets after the writes of the batch were sent. The caller
    /// passes the same Agents in the same order.
    // formal: no decision — Release each unused reservation, then settle each ended turn, and keep the first error.
    pub async fn finish_retired_settlements(
        &self,
        effects: &impl BatchSettlementEffects,
        agents: &[RetiredAgentSettlement<'_>],
        at: &str,
        planned: PlannedBudgetSettlements,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        for command in &planned.unexecuted_commands {
            effects.release_ended_budget(command, session).await?;
        }
        for index in planned.active_turn_agent_indices {
            effects
                .settle_ended_turn(agents[index].previous_agent, at, session)
                .await?;
        }
        Ok(())
    }

    // formal: no decision — Read the unfinished commands of these Agents in lane order.
    async fn unfinished_rows(
        &self,
        agents: &[RetiredAgentSettlement<'_>],
        session: &mut ClientSession,
    ) -> Result<Vec<Document>, ApplyError> {
        let agents: Vec<_> = agents
            .iter()
            .map(|target| target.previous_agent.id.as_str())
            .collect();
        let mut cursor = self
            .command_rows()
            .find(doc! { "agent_id": { "$in": agents }, "status": { "$in": records::UNFINISHED } })
            .sort(doc! { "agent_id": 1, "agent_order": 1 })
            .session(&mut *session)
            .await?;
        let mut rows = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await {
            rows.push(row?);
        }
        Ok(rows)
    }

    // formal: no decision — Read the lanes of the Agents that have commands. Without a command nothing is read.
    async fn lanes_of(
        &self,
        commands: &Commands,
        session: &mut ClientSession,
    ) -> Result<HashMap<String, Document>, ApplyError> {
        let mut lanes = HashMap::with_capacity(commands.len());
        if commands.is_empty() {
            return Ok(lanes);
        }
        let agents: Vec<_> = commands.keys().map(AgentId::as_str).collect();
        let mut rows = self
            .command_lanes()
            .find(doc! { "_id": { "$in": agents } })
            .session(&mut *session)
            .await?;
        while let Some(row) = rows.next(&mut *session).await {
            let row = row?;
            let id = row
                .get_str("_id")
                .map_err(|_| CommandLedgerError::Corrupt)?;
            lanes.insert(id.to_owned(), row);
        }
        Ok(lanes)
    }
}

// formal: core — Decode the commands of the retired Agents and refuse one from after the cutoff of its Agent. | Command ledger | Decode and compare each row before the next one. A command of another Agent is corruption. | agent_commands::unfinished_settlement::rules::command_is_inside_cutoff
#[doc(hidden)]
pub fn commands_by_agent(
    rows: Vec<Document>,
    targets: &HashMap<&str, &RetiredAgentSettlement<'_>>,
) -> Result<BTreeMap<AgentId, Vec<AdmittedAgentCommand>>, CommandLedgerError> {
    let mut commands = Commands::new();
    for row in rows {
        let command = records::read(&row)?;
        let agent = &command.receipt.envelope.agent_id;
        let target = targets
            .get(agent.as_str())
            .ok_or(CommandLedgerError::Corrupt)?;
        let dispatched = command.work.dispatch.as_ref();
        if !command_is_inside_cutoff(
            command.receipt.event_cursor,
            dispatched.map(|dispatch| dispatch.operation_sequence),
            target.event_cursor,
        ) {
            return Err(CommandLedgerError::Conflict);
        }
        commands.entry(agent.clone()).or_default().push(command);
    }
    Ok(commands)
}

/// Plan the writes of every command and then of its lane, one Agent after the
/// other, and return the commands whose reservation is released afterwards.
// formal: core — Plan the interruption of every command and the release of its lane. | Command ledger and the batch of the caller | Require that the lane gave out the order of each command before its write is planned. Also decided by agent_commands::queued_cancellation::rules::lane_covers_source, agent_commands::unfinished_settlement::rules::lane_lease_ends. | agent_commands::batch_settlement::rules::reservation_is_released
#[doc(hidden)]
pub fn stage_interruptions(
    commands: BTreeMap<AgentId, Vec<AdmittedAgentCommand>>,
    mut lanes: HashMap<String, Document>,
    (targets, at): (&HashMap<&str, &RetiredAgentSettlement<'_>>, &str),
    budgets: Option<HashMap<String, Document>>,
    namespaces: &CommandNamespaces,
    batch: &mut impl InterruptionBatch,
) -> Result<Vec<AdmittedAgentCommand>, CommandLedgerError> {
    let mut released = Vec::new();
    for (agent, commands) in commands {
        let target = targets
            .get(agent.as_str())
            .ok_or(CommandLedgerError::Corrupt)?;
        let row = lanes
            .remove(agent.as_str())
            .ok_or(CommandLedgerError::Corrupt)?;
        let mut lane = lane_records::read(&row, agent.as_str())?;
        let evidence = interruption_evidence(
            target.previous_agent,
            (target.op_id, target.op_fence),
            target.event_cursor,
            at,
        )?;
        for mut command in commands {
            if !lane_covers_source(lane.last_order, command.receipt.agent_order) {
                return Err(CommandLedgerError::Corrupt);
            }
            let id = command.receipt.envelope.command_id.as_str();
            let held_for = lane.lease.as_ref().map(|lease| &lease.claim.command_id);
            if lane_lease_ends(held_for.map(|held| held.as_str()), id) {
                lane.lease = None;
            }
            let budget = budgets
                .as_ref()
                .map(|rows| rows.contains_key(&format!("command:{id}")));
            let (filter, update) = interruption_write(&mut command, &evidence)?;
            batch.update_one(namespaces.commands.clone(), filter, update);
            if reservation_is_released(command.work.dispatch.is_some(), budget) {
                released.push(command);
            }
        }
        batch.update_one(
            namespaces.lanes.clone(),
            doc! { "_id": agent.as_str() },
            doc! { "$set": lane_records::fields(&lane)? },
        );
    }
    Ok(released)
}
