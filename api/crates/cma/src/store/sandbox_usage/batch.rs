//! Batched in-transaction usage folding for multi-event lifecycle commits.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent};
use layer2_core::sandbox_usage::{observe, rebaseline};
use mongodb::{bson::Document, ClientSession};

use super::{event_document, load_previous_state, persist_usage_state, TransactionEventError};
use crate::store::sandbox_mongo::MongoSandboxStore;

pub(in crate::store) async fn lifecycle_events_for_document_with_usage(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    events: &[SandboxEvent],
    expected_revision: Option<u64>,
    prefetched_usage: Option<Option<Document>>,
) -> Result<Sandbox, TransactionEventError> {
    let sandbox =
        crate::store::sandboxes::read_sandbox(document).map_err(TransactionEventError::Domain)?;
    if events.is_empty() {
        return Ok(sandbox);
    }
    let initial =
        load_previous_state(&store.sandbox_usage, session, &sandbox, prefetched_usage).await?;
    let initial_revision = initial.as_ref().map(|state| state.revision);
    let mut state = initial;
    let mut emitted = Vec::with_capacity(events.len());
    for event in events {
        let expected_source = (
            event.seq.saturating_sub(1),
            expected_revision.unwrap_or(sandbox.revision),
        );
        let observation = match &state {
            Some(previous)
                if (previous.source_seq, previous.source_revision) != expected_source =>
            {
                rebaseline(previous, &sandbox, event.seq, &event.appended_at)
            }
            _ => observe(
                state.as_ref(),
                &sandbox,
                event.seq,
                &event.appended_at,
                false,
            ),
        }
        .map_err(|error| {
            TransactionEventError::Domain(SandboxStoreError::Corrupt(error.to_string()))
        })?;
        if let Some((next_state, usage_event)) = observation {
            state = Some(next_state.clone());
            emitted.push((next_state, usage_event));
        }
    }
    let Some((final_state, _)) = emitted.last() else {
        return Ok(sandbox);
    };
    persist_usage_state(
        &store.sandbox_usage,
        session,
        &sandbox,
        initial_revision,
        final_state,
    )
    .await?;
    let mut event_docs = emitted
        .iter()
        .map(|(_, event)| event_document(event))
        .collect::<Result<Vec<_>, _>>()
        .map_err(TransactionEventError::Domain)?;
    if event_docs.len() == 1 {
        store
            .sandbox_usage_events
            .insert_one(event_docs.pop().expect("single usage event"))
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
    } else {
        store
            .sandbox_usage_events
            .insert_many(event_docs)
            .ordered(true)
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
    }
    if let Some(capture) = &store.usage_capture {
        for (state, event) in &emitted {
            capture.record(session, state, event, &sandbox).await?;
        }
    }
    Ok(sandbox)
}
