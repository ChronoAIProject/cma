use cma_core_store::command_settlement_readback::{read, READBACK_BUDGET};
use layer2_core::sandbox::agent_io::AdmittedAgentCommand;
use mongodb::bson::Timestamp;

use super::MongoSandboxStore;
use crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;
use crate::telemetry::command_reconcile::{self, SettlementConfirmation};

/// A durable terminal state can come from a peer while the local commit is
/// uncertain. Use this observation for logging only.
pub(in crate::store) async fn observe(
    store: &MongoSandboxStore,
    expected: &AdmittedAgentCommand,
    transaction_attempt: usize,
    operation_time: Option<Timestamp>,
) {
    let id = &expected.receipt.envelope.command_id;
    match tokio::time::timeout(
        READBACK_BUDGET,
        read(
            &store.client,
            &store.agent_commands,
            expected,
            operation_time,
            DOCUMENT_SCHEMA_VERSION,
        ),
    )
    .await
    {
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
