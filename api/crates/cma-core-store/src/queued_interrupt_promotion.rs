//! Retained queued-interrupt provenance and the exact competing promotion query.

use cma_kit_mongo::signed;
use layer2_core::sandbox::agent_io::{
    CommandLedgerError, QueuedInterruptBinding, QueuedInterruptReservation,
};
use mongodb::bson::{doc, Document};

use crate::command_records::UNFINISHED;

pub mod rules;

use rules::{sidecar, source_identity, ExpectedSource, RetainedSource, Sidecar, Source};

// formal: core — Require a sidecar exactly when the request expects one, then verify retained provenance. | queued_interrupt_promotion::rules::sidecar | queued_interrupt_promotion::rules::source_identity
pub fn retained(
    row: &Document,
    request: Option<&QueuedInterruptReservation>,
) -> Result<Option<QueuedInterruptBinding>, CommandLedgerError> {
    match sidecar(request, row.get("queued_interrupt")) {
        Sidecar::Plain => Ok(None),
        Sidecar::Conflict => Err(CommandLedgerError::IdempotencyConflict),
        Sidecar::Check(request, wire) => {
            let binding: QueuedInterruptBinding =
                mongodb::bson::deserialize_from_bson(wire.clone())
                    .map_err(|_| CommandLedgerError::Corrupt)?;
            if !source_identity(
                ExpectedSource(Source {
                    response: request.source.response_id.as_str(),
                    command: request.source.source_command_id.as_str(),
                    revision: request.source.expected_command_revision,
                }),
                RetainedSource(Source {
                    response: binding.source.response_id.as_str(),
                    command: binding.source.source_command_id.as_str(),
                    revision: binding.source.expected_command_revision,
                }),
            ) {
                return Err(CommandLedgerError::IdempotencyConflict);
            }
            Ok(Some(binding))
        }
    }
}

// formal: core — Match competing unfinished promotions for this Agent incarnation and signed turn. | cma_kit_mongo::integer::signed_value
pub fn competing_filter(
    agent: &str,
    created_at: &str,
    turn: u64,
) -> Result<Document, CommandLedgerError> {
    let turn = signed(turn, "interrupt turn").map_err(|_| CommandLedgerError::Corrupt)?;
    Ok(doc! {
        "agent_id": agent,
        "status": {"$in": &UNFINISHED[..]},
        "record.receipt.admitted_at": {"$gte": created_at},
        "record.receipt.envelope.command.type": "message",
        "record.receipt.envelope.command.order.type": "interrupt_after_turn",
        "record.receipt.envelope.command.order.turn_sequence": turn,
    })
}
