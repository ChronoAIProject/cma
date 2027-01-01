//! Diagnostic observation of a command settlement after an uncertain commit.

use layer2_core::sandbox::agent_io::AdmittedAgentCommand;
use mongodb::bson::Timestamp;

use super::reconcile_telemetry::{settled, SettlementConfirmation};
use super::READBACK_BUDGET;
use crate::CoreStore;

impl CoreStore {
    /// A durable terminal state can come from a peer while the local commit is
    /// uncertain. Use this observation for logging only.
    // formal: no decision — Report each answer of the confirmed readback under its own event within the shared budget.
    pub async fn observe_command_settlement(
        &self,
        expected: &AdmittedAgentCommand,
        transaction_attempt: usize,
        operation_time: Option<Timestamp>,
    ) {
        let id = &expected.receipt.envelope.command_id;
        let readback = self.terminal_command_readback(expected, operation_time);
        match tokio::time::timeout(READBACK_BUDGET, readback).await {
            Ok(Ok(Some(command))) => settled(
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
}
