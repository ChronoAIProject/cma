use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandLedgerError};
use mongodb::bson::Timestamp;

use super::MongoSandboxStore;
use crate::telemetry::command_reconcile::{self, SettlementConfirmation};

use cma_core_store::agent_commands::READBACK_BUDGET;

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
    store
        .core()
        .terminal_command_readback_in_session(expected, &mut session)
        .await
}
