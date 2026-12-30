use cma_core_store::{
    queued_input_edit::rules::lane_contains,
    queued_interrupt_promotion::{
        competing_filter,
        rules::{source_read, SourceRead},
    },
};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, CommandLedgerError, QueuedInterruptBinding, QueuedInterruptReservation,
};
use mongodb::{bson::doc, ClientSession};

use super::super::{lane_records, records, worker_apply, ApplyError};
use crate::store::{agents::read_agent, sandbox_mongo::MongoSandboxStore};

pub(super) use cma_core_store::queued_interrupt_promotion::retained;

// formal: core — Restore a committed source directly and allow only a fenced fresh promotion. | queued_interrupt_promotion::rules::source_read
pub(super) async fn source(
    store: &MongoSandboxStore,
    request: &QueuedInterruptReservation,
    binding: &QueuedInterruptBinding,
    existing: bool,
    session: &mut ClientSession,
) -> Result<AdmittedAgentCommand, ApplyError> {
    let read = store
        .agent_commands
        .find_one(doc! {"_id": binding.source.source_command_id.as_str()})
        .session(&mut *session)
        .await?
        .as_ref()
        .map(records::read)
        .transpose()?;
    let mut response = match source_read(read, existing) {
        SourceRead::Retained(response) => return Ok(response),
        SourceRead::Fresh(response) => response,
        SourceRead::MissingRetained => return Err(CommandLedgerError::Corrupt.into()),
        SourceRead::MissingFresh => return Err(CommandLedgerError::NotFound.into()),
    };
    let id = request.pair.message.envelope.agent_id.as_str();
    let row = store
        .agents
        .find_one(doc! {"_id": id})
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    let agent = read_agent(&row).map_err(|_| CommandLedgerError::Corrupt)?;
    let order = store
        .agent_command_orders
        .find_one(doc! {"_id": id})
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::Corrupt)?;
    let mut lane = lane_records::read(&order, id)?;
    let revision = response.revision;
    request.consume(&agent, &mut response, &mut lane)?;
    if !lane_contains(lane.last_order, response.receipt.agent_order) {
        return Err(CommandLedgerError::Corrupt.into());
    }
    // Concurrent promotions write the same lane. A transaction retry sees
    // the winner here, before withdrawing the second queued message.
    let filter = competing_filter(
        id,
        &agent.created_at,
        request.pair.control.target.turn_sequence,
    )?;
    if store
        .agent_commands
        .find_one(filter)
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await?
        .is_some()
    {
        return Err(CommandLedgerError::Conflict.into());
    }
    worker_apply::write(store, &response, revision, &lane, session).await?;
    Ok(response)
}
