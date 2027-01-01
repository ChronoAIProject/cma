//! Attach the Usage fold to the original Sandbox decoder and capture port.

use super::{
    usage_event_source, usage_persistence, usage_write_error, MongoSandboxStore, Sandbox,
    SandboxEvent, TransactionEventError,
};
use cma_usage::{sandbox_usage::Observation, usage_batch::PlannedUsageWrites};
use mongodb::{bson::Document, ClientSession};

// formal: blocked — Supply the actual canonical event frames and retained MongoDB session to the proved usage_expected_source fold. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
pub(in crate::store) async fn plan_lifecycle_events_for_sandbox(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    events: &[SandboxEvent],
    expected_revision: Option<u64>,
    prefetched: Option<Option<Document>>,
) -> Result<Option<PlannedUsageWrites>, TransactionEventError> {
    usage_persistence(store)
        .plan_lifecycle_events(
            session,
            &Observation::from(sandbox),
            events.iter().map(usage_event_source),
            expected_revision,
            prefetched,
        )
        .await
        .map_err(usage_write_error)
}

// formal: blocked — Read the retained MongoDB Sandbox and keep application capture after the proved usage_batch_write order. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
pub(in crate::store) async fn lifecycle_events_for_document_with_usage(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    events: &[SandboxEvent],
    expected_revision: Option<u64>,
    prefetched: Option<Option<Document>>,
) -> Result<Sandbox, TransactionEventError> {
    let sandbox =
        crate::store::sandboxes::read_sandbox(document).map_err(TransactionEventError::Domain)?;
    let emitted = usage_persistence(store)
        .record_lifecycle_events(
            session,
            &Observation::from(&sandbox),
            events.iter().map(usage_event_source),
            expected_revision,
            prefetched,
        )
        .await
        .map_err(usage_write_error)?;
    if let Some(capture) = &store.usage_capture {
        for (state, event) in &emitted {
            capture.record(session, state, event, &sandbox).await?;
        }
    }
    Ok(sandbox)
}
