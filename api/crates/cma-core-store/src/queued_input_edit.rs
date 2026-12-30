//! Validate queued input replay and carry out its ordered persistence plan.

use std::future::Future;

use layer2_core::sandbox::agent_io::{CommandLedgerError, QueuedInputBinding};
use mongodb::bson::Document;

pub mod rules;

use rules::{receipt_writes, QueuedWrite};

// formal: blocked — mongodb::bson::deserialize_from_bson decodes the retained edit sidecar unchanged.
pub fn binding(document: &Document) -> Result<Option<QueuedInputBinding>, CommandLedgerError> {
    document
        .get("queued_input_edit")
        .map(|value| {
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)
        })
        .transpose()
}

// formal: core — Run the checked fence, source/lane, optional audit, and receipt order. | queued_input_edit::rules::receipt_writes
pub async fn apply_receipt<P, T, E, F>(
    port: P,
    audit: Option<T>,
    mut write: impl FnMut(P, QueuedWrite<T>) -> F,
) -> Result<(), E>
where
    F: Future<Output = Result<P, E>>,
{
    let (first, second, audit, last) = receipt_writes(audit);
    let port = write(port, first).await?;
    let mut port = write(port, second).await?;
    if let Some(audit) = audit {
        port = write(port, audit).await?;
    }
    write(port, last).await.map(|_| ())
}
