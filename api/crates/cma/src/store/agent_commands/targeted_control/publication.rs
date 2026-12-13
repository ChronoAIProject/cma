use layer2_core::sandbox::{
    agent_io::{
        AgentOwner, AgentResponseStatus, CommandFailure, CommandFailureCode, CommandLedgerError,
    },
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind, AgentStatus,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::super::{reconcile_park, records, ApplyError};
use super::read_turn_cancel;
use crate::store::{
    agent_conversation_store::ConversationReceipt,
    sandbox_mongo::{signed, MongoSandboxStore},
};

/// Called only for a fresh live recorder publication in its ownership-fenced transaction.
pub(in crate::store) async fn settle_published_interrupt(
    store: &MongoSandboxStore,
    previous: &Agent,
    receipt: &ConversationReceipt,
    tx: &mut ClientSession,
) -> Result<(), ApplyError> {
    let Some(operation) = &previous.conversation.operation else {
        return Ok(());
    };
    let turn = operation.turn_sequence;
    if receipt.agent.status != AgentStatus::Ready
        || receipt.agent.conversation.active_turn.is_some()
        || previous.conversation.active_turn != Some(turn)
        || previous.conversation.runtime_generation != Some(operation.runtime_generation)
        || operation.intent.kind() != AgentOperationKind::Interrupt
    {
        return Ok(());
    }
    let Some(cutoff) = receipt.logs.iter().find(|entry| {
        matches!(entry.kind, AgentLogKind::TurnInterrupted { turn_sequence }
            | AgentLogKind::TurnCompleted { turn_sequence } if turn_sequence == turn)
    }) else {
        return Ok(());
    };
    let completed = matches!(cutoff.kind, AgentLogKind::TurnCompleted { .. });
    if completed {
        // Never release a lane while a write to the runtime may still be pending.
        if operation.state != AgentOperationDelivery::WriteConfirmed {
            return Ok(());
        }
    } else if !receipt.logs.iter().any(|entry| {
        entry.seq < cutoff.seq
            && entry.kind
                == (AgentLogKind::OperationDeliveryChanged {
                    operation_sequence: operation.sequence,
                    operation: AgentOperationKind::Interrupt,
                    state: AgentOperationDelivery::ExecutionObserved,
                })
    }) {
        return Ok(());
    }
    let signed = |value| i64::try_from(value).map_err(|_| CommandLedgerError::Corrupt);
    let mut candidates = store.agent_commands.find(doc! {
        "agent_id": previous.id.as_str(),
        "record.receipt.envelope.command.type": "interrupt",
        "record.receipt.event_cursor": {"$gte": signed(turn)?, "$lt": signed(operation.sequence)?},
        "record.work.dispatch.operation_sequence": signed(operation.sequence)?,
        "record.work.dispatch.turn_sequence": signed(turn)?,
        "record.work.dispatch.runtime_generation": signed(operation.runtime_generation)?,
    }).limit(2).session(&mut *tx).await?;
    let Some(row) = candidates.next(&mut *tx).await.transpose()? else {
        return Ok(());
    };
    if candidates.next(&mut *tx).await.transpose()?.is_some()
        || reconcile_park::parked(&row)
        || reconcile_park::stop_response_recheck(&row).is_some()
    {
        return Ok(());
    }
    let mut control = records::read(&row)?;
    let Some((binding, cancel)) = read_turn_cancel(&row, &control)? else {
        return Ok(());
    };
    let dispatch = control
        .work
        .dispatch
        .as_ref()
        .ok_or(CommandLedgerError::Corrupt)?;
    if control.status != AgentResponseStatus::InProgress
        || binding.agent_created_at != previous.created_at
        || control.receipt.envelope.owner
            != (AgentOwner::Person {
                subject: previous.owner.clone(),
            })
        || dispatch.fenced_at != operation.dispatch_fenced_at
        || control
            .work
            .observation
            .as_ref()
            .is_some_and(|obs| obs.event_cursor >= cutoff.seq)
    {
        return Ok(());
    }
    let source = store
        .agent_commands
        .find_one(doc! {"_id": binding.response_command_id.as_str()})
        .session(&mut *tx)
        .await?
        .ok_or(CommandLedgerError::Corrupt)?;
    let mut response = records::read(&source)?;
    binding.validate_response(&control, &response)?;
    if response.status.is_terminal()
        || response.work.dispatch.as_ref().is_none_or(|source| {
            source.runtime_generation != operation.runtime_generation
                || source.operation_sequence >= operation.sequence
        })
    {
        return Ok(());
    }
    if completed {
        // The original response keeps its ordinary terminal and budget.
        control.status = AgentResponseStatus::Failed;
        control.work.failure = Some(CommandFailure {
            code: CommandFailureCode::TargetTurnChanged,
            at: cutoff.appended_at.clone(),
        });
        return store.write_terminal_control(&mut control, tx).await;
    }
    let proof = cancel_proof(
        cancel.operation_key,
        dispatch.claim.fence,
        cancel.runtime_generation,
        turn,
        cutoff,
    )?;
    store
        .write_cancel_outcome(&mut control, &mut response, proof, tx)
        .await
}

pub(super) fn cancel_proof(
    operation_key: &str,
    fence: u64,
    generation: u64,
    turn_sequence: u64,
    cutoff: &AgentLogEntry,
) -> Result<Document, CommandLedgerError> {
    Ok(doc! {
        "op_id": operation_key,
        "op_fence": signed(fence, "interrupt fence").map_err(|_| CommandLedgerError::Invalid)?,
        "event_cursor": signed(cutoff.seq, "turn cutoff").map_err(|_| CommandLedgerError::Invalid)?,
        "runtime_generation": signed(generation, "cancel generation").map_err(|_| CommandLedgerError::Corrupt)?,
        "turn_sequence": signed(turn_sequence, "turn sequence").map_err(|_| CommandLedgerError::Invalid)?,
        "at": &cutoff.appended_at,
    })
}
