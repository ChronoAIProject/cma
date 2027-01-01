use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, CommandLedgerError, QueuedInterruptBinding, QueuedInterruptReservation,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::super::{lane_records, records, ApplyError};
use crate::store::{
    agents::read_agent,
    sandbox_mongo::{signed, MongoSandboxStore},
};

pub(super) fn retained(
    row: &Document,
    request: Option<&QueuedInterruptReservation>,
) -> Result<Option<QueuedInterruptBinding>, CommandLedgerError> {
    match (request, row.get("queued_interrupt")) {
        (None, None) => Ok(None),
        (Some(request), Some(value)) => {
            let binding: QueuedInterruptBinding =
                mongodb::bson::deserialize_from_bson(value.clone())
                    .map_err(|_| CommandLedgerError::Corrupt)?;
            if binding.source != request.source {
                return Err(CommandLedgerError::IdempotencyConflict);
            }
            Ok(Some(binding))
        }
        _ => Err(CommandLedgerError::IdempotencyConflict),
    }
}

pub(super) async fn source(
    store: &MongoSandboxStore,
    request: &QueuedInterruptReservation,
    binding: &QueuedInterruptBinding,
    existing: bool,
    session: &mut ClientSession,
) -> Result<AdmittedAgentCommand, ApplyError> {
    let mut response = store
        .agent_commands
        .find_one(doc! {"_id": binding.source.source_command_id.as_str()})
        .session(&mut *session)
        .await?
        .as_ref()
        .map(records::read)
        .transpose()?
        .ok_or(if existing {
            CommandLedgerError::Corrupt
        } else {
            CommandLedgerError::NotFound
        })?;
    if existing {
        return Ok(response);
    }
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
    if lane.last_order < response.receipt.agent_order {
        return Err(CommandLedgerError::Corrupt.into());
    }
    // Concurrent promotions write the same lane. A transaction retry sees
    // the winner here, before withdrawing the second queued message.
    let turn = signed(request.pair.control.target.turn_sequence, "interrupt turn")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if store
        .agent_commands
        .find_one(doc! {
            "agent_id": id,
            "status": {"$in": &records::UNFINISHED[..]},
            "record.receipt.admitted_at": {"$gte": &agent.created_at},
            "record.receipt.envelope.command.type": "message",
            "record.receipt.envelope.command.order.type": "interrupt_after_turn",
            "record.receipt.envelope.command.order.turn_sequence": turn,
        })
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await?
        .is_some()
    {
        return Err(CommandLedgerError::Conflict.into());
    }
    store
        .core()
        .write_command_and_lane(store, &response, revision, &lane, session)
        .await?;
    Ok(response)
}
