//! Withdraw the queued message that an interruption puts behind the running turn.

use cma_kit_mongo::signed;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, CommandLedgerError, QueuedInterruptBinding, QueuedInterruptReservation,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    lane_records, queued_cancellation::rules::lane_covers_source, records,
    worker_writes::CommandWriteEffects, ApplyError,
};
use crate::{sandbox_storage::agent_records::read_agent, CoreStore};

#[doc(hidden)]
pub mod rules;

use rules::{
    promoted_source, promotion_place_is_free, stored_promotion, PromotedSource, StoredPromotion,
};

/// The promotion that a stored interruption names, for the same request only.
// formal: core — Return the stored promotion of a repeated interruption. | BSON | Decode the stored promotion only when the request has one too; a damaged one is corruption. | agent_commands::queued_interrupt::rules::stored_promotion
pub fn retained_promotion(
    row: &Document,
    request: Option<&QueuedInterruptReservation>,
) -> Result<Option<QueuedInterruptBinding>, CommandLedgerError> {
    let stored = row.get("queued_interrupt");
    let (requested, found) = (request.is_some(), stored.is_some());
    if stored_promotion(requested, found, None) == StoredPromotion::Without {
        return Ok(None);
    }
    let (Some(request), Some(value)) = (request, stored) else {
        return Err(CommandLedgerError::IdempotencyConflict);
    };
    let binding: QueuedInterruptBinding = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|_| CommandLedgerError::Corrupt)?;
    match stored_promotion(requested, found, Some(binding.source == request.source)) {
        StoredPromotion::Keep => Ok(Some(binding)),
        _ => Err(CommandLedgerError::IdempotencyConflict),
    }
}

impl CoreStore {
    /// Read the promoted message, and withdraw it when the promotion is new.
    // formal: core — Return the message of a stored promotion, or withdraw it for a new one. | MongoDB driver and command ledger | Withdraw only on the session of the interruption. | agent_commands::queued_interrupt::rules::promoted_source
    pub async fn promoted_source_in_session(
        &self,
        effects: &impl CommandWriteEffects,
        request: &QueuedInterruptReservation,
        binding: &QueuedInterruptBinding,
        existing: bool,
        session: &mut ClientSession,
    ) -> Result<AdmittedAgentCommand, ApplyError> {
        let source = self
            .read_command_in_session(&binding.source.source_command_id, session)
            .await?;
        match (promoted_source(source.is_some(), existing), source) {
            (PromotedSource::Return, Some(source)) => Ok(source),
            (PromotedSource::Withdraw, Some(source)) => {
                self.withdraw_promoted_source(effects, request, source, session)
                    .await
            }
            (PromotedSource::NotFound, _) => Err(CommandLedgerError::NotFound.into()),
            _ => Err(CommandLedgerError::Corrupt.into()),
        }
    }

    // formal: core — Withdraw one queued message for the promotion behind the running turn. | MongoDB driver, command ledger and Layer 2 promotion contract | Read the Agent, then its lane; the promotion contract decides before the order of the message and the place behind the turn are checked, then the message and its lane are written once. Also decided by agent_commands::queued_cancellation::rules::lane_covers_source. | agent_commands::queued_interrupt::rules::promotion_place_is_free
    async fn withdraw_promoted_source(
        &self,
        effects: &impl CommandWriteEffects,
        request: &QueuedInterruptReservation,
        mut response: AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<AdmittedAgentCommand, ApplyError> {
        let id = request.pair.message.envelope.agent_id.as_str();
        let row = self
            .agents()
            .find_one(doc! {"_id": id})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        let agent = read_agent(&row, effects.agent_row_repairs())
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let order = self
            .command_lanes()
            .find_one(doc! {"_id": id})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        let mut lane = lane_records::read(&order, id)?;
        let revision = response.revision;
        request.consume(&agent, &mut response, &mut lane)?;
        if !lane_covers_source(lane.last_order, response.receipt.agent_order) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        // Concurrent promotions write the same lane. A transaction retry sees
        // the winner here, before withdrawing the second queued message.
        let turn = signed(request.pair.control.target.turn_sequence, "interrupt turn")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let waiting = self
            .command_rows()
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
            .await?;
        if !promotion_place_is_free(waiting.is_some()) {
            return Err(CommandLedgerError::Conflict.into());
        }
        self.write_command_and_lane(effects, &response, revision, &lane, session)
            .await?;
        Ok(response)
    }
}
