//! Batched in-transaction usage folding for multi-event lifecycle commits.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxStatus};
use layer2_core::sandbox_usage::{observe, rebaseline, SandboxUsage, UsageEvent};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::{
    event_document, load_previous_state, persist_usage_state, signed, state_document,
    TransactionEventError,
};
use crate::store::sandbox_mongo::MongoSandboxStore;

pub(in crate::store) enum UsageStateWrite {
    Insert(Document),
    Replace {
        filter: Document,
        document: Document,
    },
}

pub(in crate::store) struct PlannedUsageWrites {
    pub state_write: UsageStateWrite,
    pub event_docs: Vec<Document>,
    pub emitted: Vec<(SandboxUsage, UsageEvent, Option<SandboxStatus>)>,
}

/// Fold lifecycle events for an already-constructed `Sandbox` aggregate into
/// planned `sandbox_usage` and `sandbox_usage_events` write documents without
/// re-decoding the parent BSON document.
pub(in crate::store) async fn plan_lifecycle_events_for_sandbox(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    events: &[SandboxEvent],
    previous_revision: u64,
    prefetched_usage: Option<Option<Document>>,
) -> Result<Option<PlannedUsageWrites>, TransactionEventError> {
    if events.is_empty() {
        return Ok(None);
    }
    let initial =
        load_previous_state(&store.sandbox_usage, session, sandbox, prefetched_usage).await?;
    let initial_revision = initial.as_ref().map(|state| state.revision);
    let mut state = initial;
    let mut emitted = Vec::with_capacity(events.len());
    let mut expected_revision = previous_revision;
    for event in events {
        let expected_source = (event.seq.saturating_sub(1), expected_revision);
        let observation = match &state {
            Some(previous)
                if (previous.source_seq, previous.source_revision) != expected_source =>
            {
                rebaseline(previous, sandbox, event.seq, &event.appended_at)
            }
            _ => observe(
                state.as_ref(),
                sandbox,
                event.seq,
                &event.appended_at,
                false,
            ),
        }
        .map_err(|error| {
            TransactionEventError::Domain(SandboxStoreError::Corrupt(error.to_string()))
        })?;
        if let Some((next_state, usage_event)) = observation {
            let prior = super::prior_lifecycle(state.as_ref(), &usage_event);
            state = Some(next_state.clone());
            emitted.push((next_state, usage_event, prior));
            expected_revision = sandbox.revision;
        }
    }
    let Some((final_state, _, _)) = emitted.last() else {
        return Ok(None);
    };
    let state_doc = state_document(final_state).map_err(TransactionEventError::Domain)?;
    let state_write = if let Some(previous_revision) = initial_revision {
        let revision = signed(previous_revision, "usage revision")
            .map_err(|why| TransactionEventError::Domain(SandboxStoreError::Corrupt(why)))?;
        UsageStateWrite::Replace {
            filter: doc! {
                "_id": sandbox.id.as_str(),
                "owner": sandbox.owner.as_str(),
                "revision": revision,
            },
            document: state_doc,
        }
    } else {
        UsageStateWrite::Insert(state_doc)
    };
    let event_docs = emitted
        .iter()
        .map(|(_, event, _)| event_document(event))
        .collect::<Result<Vec<_>, _>>()
        .map_err(TransactionEventError::Domain)?;
    Ok(Some(PlannedUsageWrites {
        state_write,
        event_docs,
        emitted,
    }))
}

pub(in crate::store) async fn lifecycle_events_for_document_with_usage(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    events: &[SandboxEvent],
    previous_revision: u64,
    prefetched_usage: Option<Option<Document>>,
) -> Result<Sandbox, TransactionEventError> {
    let sandbox =
        crate::store::sandboxes::read_sandbox(document).map_err(TransactionEventError::Domain)?;
    let Some(mut planned) = plan_lifecycle_events_for_sandbox(
        store,
        session,
        &sandbox,
        events,
        previous_revision,
        prefetched_usage,
    )
    .await?
    else {
        return Ok(sandbox);
    };
    let initial_revision = match &planned.state_write {
        UsageStateWrite::Insert(_) => None,
        UsageStateWrite::Replace { filter, .. } => filter
            .get_i64("revision")
            .ok()
            .and_then(|value| u64::try_from(value).ok()),
    };
    let (final_state, _, _) = planned.emitted.last().expect("non-empty usage plan");
    persist_usage_state(
        &store.sandbox_usage,
        session,
        &sandbox,
        initial_revision,
        final_state,
    )
    .await?;
    if planned.event_docs.len() == 1 {
        store
            .sandbox_usage_events
            .insert_one(planned.event_docs.pop().expect("single usage event"))
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
    } else {
        store
            .sandbox_usage_events
            .insert_many(planned.event_docs)
            .ordered(true)
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
    }
    if let Some(capture) = &store.usage_capture {
        for (state, event, prior) in &planned.emitted {
            capture
                .record(session, state, event, &sandbox, *prior)
                .await?;
        }
    }
    Ok(sandbox)
}
