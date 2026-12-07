//! Batched unfinished-command settlement for sandbox retirement.

use std::collections::{BTreeMap, HashMap};

use layer2_core::ids::AgentId;
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandLedgerError};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::super::sandbox_mongo::{signed, MongoSandboxStore};
use super::{lane_records, records, ApplyError};

pub(in crate::store) struct RetiredAgentSettlement<'a> {
    pub previous_agent: &'a Agent,
    pub op_id: &'a str,
    pub op_fence: u64,
    pub event_cursor: u64,
}

/// Settle unfinished commands for a batch of legacy Agents retired in the
/// caller's transaction. Preserves per-agent cutoff, budget, and lane invariants
/// while issuing a single `agent_commands` query across the cohort.
pub(in crate::store) async fn settle_retired_agents(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    agents: &[RetiredAgentSettlement<'_>],
    at: &str,
    prefetched_unfinished: Option<Vec<Document>>,
) -> Result<(), ApplyError> {
    if agents.is_empty() {
        return Ok(());
    }
    if layer2_core::seconds_from_rfc3339(at).is_none() {
        return Err(CommandLedgerError::Invalid.into());
    }
    let mut by_id: HashMap<&str, &RetiredAgentSettlement<'_>> =
        HashMap::with_capacity(agents.len());
    let mut agent_ids = Vec::with_capacity(agents.len());
    for target in agents {
        let agent = target.previous_agent;
        if target.op_id.is_empty()
            || target.event_cursor < agent.conversation.last_seq
            || (agent.conversation.active_turn.is_some()
                && target.event_cursor == agent.conversation.last_seq)
        {
            return Err(CommandLedgerError::Invalid.into());
        }
        records::require_interrupted_turn_budget(store, agent, tx).await?;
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

    if !grouped.is_empty() {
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
        for (agent_id, mut commands) in grouped {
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
            for command in &mut commands {
                if command.receipt.agent_order > lane.last_order {
                    return Err(CommandLedgerError::Corrupt.into());
                }
                if lane.lease.as_ref().is_some_and(|lease| {
                    lease.claim.command_id == command.receipt.envelope.command_id
                }) {
                    lane.lease = None;
                }
                records::interrupt(store, command, &evidence, tx).await?;
            }
            let result = store
                .agent_command_orders
                .update_one(
                    doc! { "_id": agent_id.as_str() },
                    doc! { "$set": lane_records::fields(&lane)? },
                )
                .session(&mut *tx)
                .await?;
            if result.matched_count != 1 {
                return Err(CommandLedgerError::Conflict.into());
            }
        }
    }

    for target in agents {
        if target.previous_agent.conversation.active_turn.is_some() {
            super::super::budget::settle_owner_stop(store, target.previous_agent, at, tx).await?;
        }
    }
    tracing::debug!(
        agents = agents.len(),
        "Staged batched unfinished command settlement for retirement"
    );
    Ok(())
}
