use std::time::Duration;

use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandLedgerError};
use mongodb::{
    bson::{doc, Timestamp},
    options::{ReadConcern, ReadPreference},
};

use super::{records, MongoSandboxStore};
use crate::telemetry::command_reconcile::{self, SettlementConfirmation};

const READBACK_BUDGET: Duration = Duration::from_secs(2);

/// A durable terminal state can come from a peer while the local commit is
/// uncertain. Use this observation for logging only.
pub(in crate::store) async fn observe(
    store: &MongoSandboxStore,
    expected: &AdmittedAgentCommand,
    transaction_attempt: usize,
    operation_time: Option<Timestamp>,
) {
    let id = &expected.receipt.envelope.command_id;
    match tokio::time::timeout(READBACK_BUDGET, read(store, expected, operation_time)).await {
        Ok(Ok(Some(command))) => command_reconcile::settled(
            id,
            transaction_attempt,
            command.status,
            SettlementConfirmation::MajorityReadback,
        ),
        Ok(Ok(None)) => {}
        Ok(Err(error)) => {
            tracing::debug!(command_id = %id, transaction_attempt, code = error.code(),
                "Dispatched command settlement readback failed");
        }
        Err(_) => {
            tracing::debug!(command_id = %id, transaction_attempt,
                "Dispatched command settlement readback timed out");
        }
    }
}

async fn read(
    store: &MongoSandboxStore,
    expected: &AdmittedAgentCommand,
    operation_time: Option<Timestamp>,
) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
    let mut session = store
        .client
        .start_session()
        .causal_consistency(true)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    if let Some(at) = operation_time {
        session.advance_operation_time(at);
    }
    let row = store
        .agent_commands
        .find_one(doc! { "_id": expected.receipt.envelope.command_id.as_str() })
        .read_concern(ReadConcern::majority())
        .selection_criteria(ReadPreference::Primary.into())
        .max_time(READBACK_BUDGET)
        .session(&mut session)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    let command = row.as_ref().map(records::read).transpose()?;
    Ok(command.filter(|command| {
        command.status.is_terminal()
            && command.revision >= expected.revision
            && command.receipt == expected.receipt
            && command.work.dispatch == expected.work.dispatch
    }))
}
