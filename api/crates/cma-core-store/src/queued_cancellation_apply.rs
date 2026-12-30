//! Retained queued-cancellation observations and revive receipt lookup.

use std::future::Future;

use layer2_core::sandbox::agent_io::{CommandLedgerError, QueuedCancellationBinding};
use mongodb::bson::{doc, Document};

pub mod rules;

use rules::{revive_receipt_bounds, stale_source_writes, StaleSourceWrite};

// formal: blocked — mongodb::bson::deserialize_from_bson decodes the existing cancellation sidecar.
pub fn binding(
    document: &Document,
) -> Result<Option<QueuedCancellationBinding>, CommandLedgerError> {
    document
        .get("queued_cancellation")
        .map(|value| {
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)
        })
        .transpose()
}

// formal: core — Materialize the revive lookup with signed source coordinates. | queued_cancellation_apply::rules::revive_receipt_bounds
pub fn revive_receipt_filter(
    agent_id: &str,
    source_id: &str,
    source_order: u64,
    source_revision: u64,
) -> Result<Document, CommandLedgerError> {
    let (order, prior) =
        revive_receipt_bounds(source_order, source_revision).ok_or(CommandLedgerError::Corrupt)?;
    Ok(doc! {
        "agent_id": agent_id,
        "status": "completed",
        "agent_order": {"$gt": order},
        "queued_cancellation.target.source_command_id": source_id,
        "queued_cancellation.target.expected_command_revision": prior,
    })
}

// formal: core — A stale cancellation fences the irrevocable source write before touching resources. | queued_cancellation_apply::rules::stale_source_writes
pub async fn fence_stale_source<P, E, F>(
    port: P,
    mut write: impl FnMut(P, StaleSourceWrite) -> F,
) -> Result<(), E>
where
    F: Future<Output = Result<P, E>>,
{
    let (first, second) = stale_source_writes();
    let port = write(port, first).await?;
    write(port, second).await.map(|_| ())
}
