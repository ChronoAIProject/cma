//! Batched unfinished-command settlement for sandbox retirement.

use std::collections::{BTreeMap, HashMap};

use layer2_core::ids::AgentId;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentResponseStatus, CommandLedgerError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::super::native_retirement_action::bulk_batch::{
    RetirementWriteBatch, WriteCheck, WriteErrorClass,
};
use super::super::sandbox_mongo::{read_record, signed, MongoSandboxStore};
use super::super::sandbox_transactions::atomic_retire::retire_prefetch::PrefetchedCommandSettlement;
use super::{lane_records, records, ApplyError};

pub(in crate::store) struct RetiredAgentSettlement<'a> {
    pub previous_agent: &'a Agent,
    pub op_id: &'a str,
    pub op_fence: u64,
    pub event_cursor: u64,
}

#[derive(Default)]
pub(in crate::store) struct PlannedBudgetSettlements {
    unexecuted_commands: Vec<AdmittedAgentCommand>,
    active_turn_agent_indices: Vec<usize>,
}

/// Plan unfinished-command and lane-order interruption writes for a batch of
/// retired Agents onto `batch`, using prefetched commands, lane orders, and
/// model-budget rows with zero extra reads when available.
pub(in crate::store) async fn plan_retired_agents_batch(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    agents: &[RetiredAgentSettlement<'_>],
    at: &str,
    prefetched: Option<PrefetchedCommandSettlement>,
    batch: &mut RetirementWriteBatch,
) -> Result<PlannedBudgetSettlements, ApplyError> {
    if agents.is_empty() {
        return Ok(PlannedBudgetSettlements::default());
    }
    if layer2_core::seconds_from_rfc3339(at).is_none() {
        return Err(CommandLedgerError::Invalid.into());
    }
    let (prefetched_unfinished, prefetched_orders, prefetched_budgets) = match prefetched {
        Some(prefetched) => (
            Some(prefetched.unfinished_commands),
            Some(prefetched.command_orders),
            Some(prefetched.model_budgets),
        ),
        None => (None, None, None),
    };

    let mut by_id: HashMap<&str, &RetiredAgentSettlement<'_>> =
        HashMap::with_capacity(agents.len());
    let mut agent_ids = Vec::with_capacity(agents.len());
    let mut active_turn_agent_indices = Vec::new();
    for (idx, target) in agents.iter().enumerate() {
        let agent = target.previous_agent;
        if target.op_id.is_empty()
            || target.event_cursor < agent.conversation.last_seq
            || (agent.conversation.active_turn.is_some()
                && target.event_cursor == agent.conversation.last_seq)
        {
            return Err(CommandLedgerError::Invalid.into());
        }
        if let Some(turn) = agent.conversation.active_turn {
            if let Some(budgets) = prefetched_budgets.as_ref() {
                let key = super::super::budget::turn_key(agent, turn);
                if let Some(row) = budgets.get(&key) {
                    verify_prefetched_turn_budget(agent, turn, row)?;
                    active_turn_agent_indices.push(idx);
                }
            } else {
                records::require_interrupted_turn_budget(store, agent, tx).await?;
                active_turn_agent_indices.push(idx);
            }
        }
        by_id.insert(agent.id.as_str(), target);
        agent_ids.push(agent.id.as_str());
    }

    let command_rows = match prefetched_unfinished {
        Some(rows) => rows,
        None => {
            let mut cursor = store
                .agent_commands
                .find(doc! {
                    "agent_id": { "$in": agent_ids },
                    "status": { "$in": records::UNFINISHED },
                })
                .sort(doc! { "agent_id": 1, "agent_order": 1 })
                .session(&mut *tx)
                .await?;
            let mut rows = Vec::new();
            while let Some(row) = cursor.next(&mut *tx).await {
                rows.push(row?);
            }
            rows
        }
    };
    let mut grouped: BTreeMap<AgentId, Vec<AdmittedAgentCommand>> = BTreeMap::new();
    for row in command_rows {
        let command = records::read(&row)?;
        let target = by_id
            .get(command.receipt.envelope.agent_id.as_str())
            .ok_or(CommandLedgerError::Corrupt)?;
        if command.receipt.event_cursor > target.event_cursor
            || command
                .work
                .dispatch
                .as_ref()
                .is_some_and(|dispatch| dispatch.operation_sequence > target.event_cursor)
        {
            return Err(CommandLedgerError::Conflict.into());
        }
        grouped
            .entry(command.receipt.envelope.agent_id.clone())
            .or_default()
            .push(command);
    }

    let mut unexecuted_commands = Vec::new();
    if !grouped.is_empty() {
        let mut lanes = match prefetched_orders {
            Some(orders) => orders,
            None => load_command_orders(store, tx, &grouped).await?,
        };
        for (agent_id, commands) in grouped {
            let target = by_id
                .get(agent_id.as_str())
                .ok_or(CommandLedgerError::Corrupt)?;
            let agent = target.previous_agent;
            let lane_row = lanes
                .remove(agent_id.as_str())
                .ok_or(CommandLedgerError::Corrupt)?;
            let mut lane = lane_records::read(&lane_row, agent_id.as_str())?;
            let evidence = doc! {
                "op_id": target.op_id,
                "op_fence": signed(target.op_fence, "settlement fence").map_err(|_| CommandLedgerError::Invalid)?,
                "event_cursor": signed(target.event_cursor, "output cutoff").map_err(|_| CommandLedgerError::Invalid)?,
                "turn_sequence": agent.conversation.active_turn
                    .map(|sequence| signed(sequence, "interrupted turn"))
                    .transpose()
                    .map_err(|_| CommandLedgerError::Invalid)?,
                "runtime_generation": agent.conversation.runtime_generation
                    .map(|generation| signed(generation, "interrupted runtime generation"))
                    .transpose()
                    .map_err(|_| CommandLedgerError::Invalid)?,
                "at": at,
            };
            for mut command in commands {
                if command.receipt.agent_order > lane.last_order {
                    return Err(CommandLedgerError::Corrupt.into());
                }
                if lane.lease.as_ref().is_some_and(|lease| {
                    lease.claim.command_id == command.receipt.envelope.command_id
                }) {
                    lane.lease = None;
                }
                stage_command_interrupt(store, &mut command, &evidence, batch)?;
                if command.work.dispatch.is_none() {
                    let needs_release = prefetched_budgets.as_ref().is_none_or(|budgets| {
                        let key =
                            format!("command:{}", command.receipt.envelope.command_id.as_str());
                        budgets.contains_key(&key)
                    });
                    if needs_release {
                        unexecuted_commands.push(command);
                    }
                }
            }
            batch.push_update_one(
                store.agent_command_orders.namespace(),
                doc! { "_id": agent_id.as_str() },
                doc! { "$set": lane_records::fields(&lane)? },
                false,
                WriteCheck::MatchedOneCommand,
                WriteErrorClass::Default,
            );
        }
    }

    tracing::debug!(
        agents = agents.len(),
        "Planned batched unfinished command settlement for retirement"
    );
    Ok(PlannedBudgetSettlements {
        unexecuted_commands,
        active_turn_agent_indices,
    })
}

/// Apply any post-batch model-budget releases/stops that had active budget rows.
pub(in crate::store) async fn finish_budget_settlements(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    agents: &[RetiredAgentSettlement<'_>],
    at: &str,
    planned: PlannedBudgetSettlements,
) -> Result<(), ApplyError> {
    for command in &planned.unexecuted_commands {
        super::super::budget::release_unexecuted(store, command, tx).await?;
    }
    for idx in planned.active_turn_agent_indices {
        super::super::budget::settle_owner_stop(store, agents[idx].previous_agent, at, tx).await?;
    }
    Ok(())
}

async fn load_command_orders(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    grouped: &BTreeMap<AgentId, Vec<AdmittedAgentCommand>>,
) -> Result<HashMap<String, Document>, ApplyError> {
    let affected_ids: Vec<&str> = grouped.keys().map(AgentId::as_str).collect();
    let mut lane_rows = store
        .agent_command_orders
        .find(doc! { "_id": { "$in": affected_ids } })
        .session(&mut *tx)
        .await?;
    let mut lanes: HashMap<String, Document> = HashMap::with_capacity(grouped.len());
    while let Some(row) = lane_rows.next(&mut *tx).await {
        let row = row?;
        let id = row
            .get_str("_id")
            .map_err(|_| CommandLedgerError::Corrupt)?
            .to_owned();
        lanes.insert(id, row);
    }
    Ok(lanes)
}

fn verify_prefetched_turn_budget(
    agent: &Agent,
    turn: u64,
    row: &Document,
) -> Result<(), ApplyError> {
    #[derive(serde::Deserialize)]
    struct TurnBudgetLineage {
        owner: layer2_core::SubjectId,
        agent_id: layer2_core::AgentId,
        turn_sequence: Option<u64>,
        runtime_generation: Option<u64>,
    }
    let lineage: TurnBudgetLineage = read_record(row).map_err(|_| CommandLedgerError::Corrupt)?;
    if lineage.owner != agent.owner
        || lineage.agent_id != agent.id
        || lineage.turn_sequence != Some(turn)
        || lineage.runtime_generation != agent.conversation.runtime_generation
    {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    Ok(())
}

fn stage_command_interrupt(
    store: &MongoSandboxStore,
    command: &mut AdmittedAgentCommand,
    evidence: &Document,
    batch: &mut RetirementWriteBatch,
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
    let mut fields = records::document(command)?;
    fields.remove("_id");
    records::set_status(&mut fields, records::INTERRUPTED)?;
    fields.insert("interruption", evidence.clone());
    batch.push_update_one(
        store.agent_commands.namespace(),
        doc! {
            "_id": command.receipt.envelope.command_id.as_str(),
            "revision": revision,
            "status": { "$in": records::UNFINISHED },
            "channel_history_seal": { "$exists": false },
        },
        doc! {
            "$set": fields,
            "$unset": {
                "model_budget_failure": "",
                "admission_capacity_failure": "",
            },
        },
        false,
        WriteCheck::MatchedOneCommand,
        WriteErrorClass::Default,
    );
    Ok(())
}
