//! Transactional lifecycle middleware and retained allocation usage ledger.

use cma_usage::checkpoint_sweep::CheckpointConflict;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind};
use layer2_core::sandbox_usage::{
    observe, observe_capture_checkpoint, observe_funded_checkpoint, rebaseline, SandboxUsage,
    UsageEvent,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, IndexModel,
};

use super::sandbox_events::TransactionEventError;
use super::sandbox_mongo::{
    read_record, record_bson, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};

pub(super) const STATES: &str = "sandbox_usage";
pub(super) const EVENTS: &str = "sandbox_usage_events";

mod batch;
pub(crate) mod billing;
pub(in crate::store) mod checkpoint;
pub(in crate::store) mod interval_index;
pub(in crate::store) mod raw_event;
mod reads;
pub(super) mod save;

pub(super) use batch::{
    lifecycle_events_for_document_with_usage, plan_lifecycle_events_for_sandbox, UsageStateWrite,
};

pub(super) async fn ensure_indexes(
    store: &MongoSandboxStore,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(
        &store.sandbox_usage,
        [IndexModel::builder()
            .keys(doc! { "owner": 1, "_id": 1 })
            .build()],
    )
    .await
    .map_err(|error| layer2_core::StoreError::Unavailable(format!("usage index: {error}")))?;
    crate::store::schema::startup_indexes(
        &store.sandbox_usage_events,
        [
            IndexModel::builder()
                .keys(doc! { "sandbox_id": 1, "revision": 1 })
                .build(),
            IndexModel::builder()
                .keys(doc! { "owner": 1, "ended_at": 1 })
                .build(),
            IndexModel::builder()
                .keys(
                    doc! { "billing_delivered": 1, "billing_retry_at": 1, "ended_at": 1, "_id": 1 },
                )
                .build(),
        ],
    )
    .await
    .map_err(|error| {
        layer2_core::StoreError::Unavailable(format!("usage event indexes: {error}"))
    })?;
    Ok(())
}

pub(super) fn state_document(state: &SandboxUsage) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": state.sandbox_id.as_str(), "owner": state.owner.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": signed(state.revision, "usage revision").map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(state).map_err(SandboxStoreError::Corrupt)?,
    })
}

pub(super) fn event_document(event: &UsageEvent) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": event.transaction_id(), "sandbox_id": event.sandbox_id.as_str(),
        "owner": event.owner.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": signed(event.revision, "usage revision").map_err(SandboxStoreError::Corrupt)?,
        "started_at": signed(event.started_at, "usage start").map_err(SandboxStoreError::Corrupt)?,
        "ended_at": signed(event.ended_at, "usage end").map_err(SandboxStoreError::Corrupt)?,
        "billing_delivered": false,
        "billing_retry_at": 0_i64, "billing_lease_until": 0_i64,
        "record": record_bson(event).map_err(SandboxStoreError::Corrupt)?,
    })
}

pub(super) fn read_state(document: &Document) -> Result<SandboxUsage, SandboxStoreError> {
    let state: SandboxUsage = read_record(document).map_err(SandboxStoreError::Corrupt)?;
    let expected = state_document(&state)?;
    for key in ["_id", "owner", "revision"] {
        if document.get(key) != expected.get(key) {
            return Err(SandboxStoreError::Corrupt(
                "usage query fields disagree with record".into(),
            ));
        }
    }
    Ok(state)
}

pub(super) fn read_event(document: &Document) -> Result<UsageEvent, SandboxStoreError> {
    let event: UsageEvent = read_record(document).map_err(SandboxStoreError::Corrupt)?;
    let expected = event_document(&event)?;
    for key in [
        "_id",
        "owner",
        "sandbox_id",
        "revision",
        "started_at",
        "ended_at",
    ] {
        if document.get(key) != expected.get(key) {
            return Err(SandboxStoreError::Corrupt(
                "usage event query fields disagree with record".into(),
            ));
        }
    }
    Ok(event)
}

/// Called after the aggregate and event have been written, using their session.
/// No asynchronous send or HTTP request is part of lifecycle persistence.
pub(super) async fn lifecycle_event(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    event: &SandboxEvent,
    expected_revision: Option<u64>,
) -> Result<(), TransactionEventError> {
    lifecycle_event_with(
        store,
        session,
        event,
        expected_revision,
        super::sandboxes::read_sandbox,
    )
    .await
}

pub(super) async fn lifecycle_event_for_document(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    event: &SandboxEvent,
    expected_revision: Option<u64>,
) -> Result<Sandbox, TransactionEventError> {
    lifecycle_event_from_document_with(
        store,
        session,
        document,
        event,
        expected_revision,
        super::sandboxes::read_sandbox,
        None,
    )
    .await
}

pub(super) async fn lifecycle_event_for_access_grant_document(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    event: &SandboxEvent,
    expected_revision: Option<u64>,
) -> Result<(), TransactionEventError> {
    if !matches!(&event.kind, SandboxEventKind::ServiceAccessRevised { .. }) {
        return Err(TransactionEventError::Domain(SandboxStoreError::Conflict));
    }
    lifecycle_event_from_document_with(
        store,
        session,
        document,
        event,
        expected_revision,
        super::agent_access_requests::grant::read_sandbox_for_access_grant,
        None,
    )
    .await
    .map(|_| ())
}

async fn lifecycle_event_with(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    event: &SandboxEvent,
    expected_revision: Option<u64>,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<(), TransactionEventError> {
    let document = store
        .sandboxes
        .find_one(doc! { "_id": event.sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(TransactionEventError::Driver)?
        .ok_or(TransactionEventError::Domain(SandboxStoreError::NotFound))?;
    lifecycle_event_from_document_with(
        store,
        session,
        &document,
        event,
        expected_revision,
        read_sandbox,
        None,
    )
    .await
    .map(|_| ())
}

async fn lifecycle_event_from_document_with(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    event: &SandboxEvent,
    expected_revision: Option<u64>,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    prefetched_usage: Option<Option<Document>>,
) -> Result<Sandbox, TransactionEventError> {
    let sandbox = read_sandbox(document).map_err(TransactionEventError::Domain)?;
    record_observation(
        store,
        session,
        &sandbox,
        event.seq,
        &event.appended_at,
        (
            event.seq.saturating_sub(1),
            expected_revision.unwrap_or(sandbox.revision),
        ),
        UsageObservation::Lifecycle,
        prefetched_usage,
    )
    .await
    .map_err(UsageRecordError::into_transaction)?;
    Ok(sandbox)
}

enum UsageRecordError {
    Conflict(CheckpointConflict),
    Transaction(TransactionEventError),
}

impl From<TransactionEventError> for UsageRecordError {
    // formal: no decision — Carry the original transaction error unchanged.
    fn from(error: TransactionEventError) -> Self {
        Self::Transaction(error)
    }
}

impl UsageRecordError {
    // formal: no decision — Project the internal conflict cause to the existing public conflict.
    fn into_transaction(self) -> TransactionEventError {
        match self {
            Self::Conflict(_) => TransactionEventError::Domain(SandboxStoreError::Conflict),
            Self::Transaction(error) => error,
        }
    }
}

pub(super) enum UsageObservation {
    Lifecycle,
    Checkpoint,
    FundedCheckpoint,
    CaptureCheckpoint,
}

impl From<bool> for UsageObservation {
    fn from(checkpoint: bool) -> Self {
        if checkpoint {
            Self::Checkpoint
        } else {
            Self::Lifecycle
        }
    }
}

pub(super) async fn record(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
    expected_source: (u64, u64),
    mode: impl Into<UsageObservation>,
) -> Result<(), TransactionEventError> {
    record_observation(
        store,
        session,
        sandbox,
        source_seq,
        at,
        expected_source,
        mode,
        None,
    )
    .await
    .map(|_| ())
    .map_err(UsageRecordError::into_transaction)
}

#[allow(clippy::too_many_arguments)]
async fn record_observation(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
    expected_source: (u64, u64),
    mode: impl Into<UsageObservation>,
    prefetched_current: Option<Option<Document>>,
) -> Result<Option<UsageEvent>, UsageRecordError> {
    let recorded = record_collections_with_current(
        (&store.sandbox_usage, &store.sandbox_usage_events),
        session,
        sandbox,
        source_seq,
        at,
        expected_source,
        mode,
        prefetched_current,
    )
    .await?;
    let Some((state, event)) = recorded else {
        return Ok(None);
    };
    if let Some(capture) = &store.usage_capture {
        capture.record(session, &state, &event, sandbox).await?;
    }
    Ok(Some(event))
}

pub(super) async fn record_collections(
    collections: (
        &mongodb::Collection<Document>,
        &mongodb::Collection<Document>,
    ),
    session: &mut ClientSession,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
    expected_source: (u64, u64),
    mode: impl Into<UsageObservation>,
) -> Result<Option<(SandboxUsage, UsageEvent)>, TransactionEventError> {
    record_collections_with_current(
        collections,
        session,
        sandbox,
        source_seq,
        at,
        expected_source,
        mode,
        None,
    )
    .await
    .map_err(UsageRecordError::into_transaction)
}

async fn load_previous_state(
    collection: &mongodb::Collection<Document>,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    prefetched_current: Option<Option<Document>>,
) -> Result<Option<SandboxUsage>, UsageRecordError> {
    let current = match prefetched_current {
        Some(current) => current,
        None => collection
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?,
    };
    let previous = current
        .as_ref()
        .map(read_state)
        .transpose()
        .map_err(TransactionEventError::Domain)?;
    if let Some(previous) = &previous {
        let created_at =
            layer2_core::sandbox_usage::timestamp(&sandbox.created_at).map_err(|error| {
                TransactionEventError::Domain(SandboxStoreError::Corrupt(error.to_string()))
            })?;
        if previous.owner != sandbox.owner || previous.created_at != created_at {
            return Err(UsageRecordError::Conflict(
                CheckpointConflict::IdentityMismatch,
            ));
        }
    }
    Ok(previous)
}

async fn persist_usage_state(
    collection: &mongodb::Collection<Document>,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    previous_revision: Option<u64>,
    state: &SandboxUsage,
) -> Result<(), UsageRecordError> {
    let document = state_document(state).map_err(TransactionEventError::Domain)?;
    if let Some(previous_revision) = previous_revision {
        let revision = signed(previous_revision, "usage revision")
            .map_err(|why| TransactionEventError::Domain(SandboxStoreError::Corrupt(why)))?;
        let updated = collection
            .replace_one(
                doc! { "_id": sandbox.id.as_str(), "owner": sandbox.owner.as_str(), "revision": revision },
                document,
            )
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
        if updated.matched_count != 1 {
            return Err(UsageRecordError::Conflict(
                CheckpointConflict::StateWriteMiss,
            ));
        }
    } else {
        collection
            .insert_one(document)
            .session(&mut *session)
            .await
            .map_err(TransactionEventError::Driver)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn record_collections_with_current(
    collections: (
        &mongodb::Collection<Document>,
        &mongodb::Collection<Document>,
    ),
    session: &mut ClientSession,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
    expected_source: (u64, u64),
    mode: impl Into<UsageObservation>,
    prefetched_current: Option<Option<Document>>,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageRecordError> {
    let previous = load_previous_state(collections.0, session, sandbox, prefetched_current).await?;
    // Compare the usage watermark with the aggregate BEFORE this write. Legacy
    // replicas can mutate it during the first rolling overlap; their missing
    // allocation edges must never be charged as one continuous known interval.
    let observation = match &previous {
        Some(previous) if (previous.source_seq, previous.source_revision) != expected_source => {
            rebaseline(previous, sandbox, source_seq, at)
        }
        _ => match mode.into() {
            UsageObservation::FundedCheckpoint => {
                observe_funded_checkpoint(previous.as_ref(), sandbox, source_seq, at)
            }
            UsageObservation::CaptureCheckpoint => {
                observe_capture_checkpoint(previous.as_ref(), sandbox, source_seq, at)
            }
            mode => observe(
                previous.as_ref(),
                sandbox,
                source_seq,
                at,
                matches!(mode, UsageObservation::Checkpoint),
            ),
        },
    }
    .map_err(|error| {
        TransactionEventError::Domain(SandboxStoreError::Corrupt(error.to_string()))
    })?;
    let Some((state, event)) = observation else {
        return Ok(None);
    };
    persist_usage_state(
        collections.0,
        session,
        sandbox,
        previous.as_ref().map(|state| state.revision),
        &state,
    )
    .await?;
    collections
        .1
        .insert_one(event_document(&event).map_err(TransactionEventError::Domain)?)
        .session(&mut *session)
        .await
        .map_err(TransactionEventError::Driver)?;
    Ok(Some((state, event)))
}
