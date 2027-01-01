//! Bind the retained Usage ledger to Sandbox transactions and capture.

use cma_usage::{
    sandbox_usage::Observation,
    usage_persistence::{self, UsagePersistence, UsageSourceEvent, UsageWriteError},
    usage_record_codec,
    usage_store_rules::{usage_lifecycle_admission, LifecycleDecoder, UsageEventTag},
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind};
use layer2_core::sandbox_usage::{SandboxUsage, UsageEvent};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::sandbox_events::TransactionEventError;
use super::sandbox_mongo::{MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};

pub(super) use cma_usage::usage_persistence::USAGE_EVENTS as EVENTS;
pub(super) use cma_usage::usage_store_rules::UsageRecordMode as UsageObservation;
pub(super) use cma_usage::ALLOCATION_STATES as STATES;

#[path = "sandbox_usage/batch_ports.rs"]
mod batch;
#[path = "sandbox_usage/billing_ports.rs"]
pub(crate) mod billing;
#[path = "sandbox_usage/checkpoint_ports.rs"]
pub(in crate::store) mod checkpoint;
#[path = "sandbox_usage/interval_index.rs"]
pub(in crate::store) mod interval_index;
#[path = "sandbox_usage/raw_event_ports.rs"]
pub(in crate::store) mod raw_event;
#[path = "sandbox_usage/reads_ports.rs"]
mod reads;
#[path = "sandbox_usage/save_ports.rs"]
pub(super) mod save;

pub(super) use batch::{
    lifecycle_events_for_document_with_usage, plan_lifecycle_events_for_sandbox,
};
pub(super) use cma_usage::usage_persistence::UsageStateWrite;

// formal: no decision — Supply the original state and ledger collections and current schema version.
fn usage_persistence(store: &MongoSandboxStore) -> UsagePersistence<'_> {
    UsagePersistence {
        states: &store.sandbox_usage,
        events: &store.sandbox_usage_events,
        version: DOCUMENT_SCHEMA_VERSION,
    }
}

// formal: blocked — Convert the original MongoDB driver failure or the exact retained-corruption and conflict results. | sandbox_usage_aborted_lifecycle_transaction_cannot_leave_billable_usage
fn usage_write_error(error: UsageWriteError) -> TransactionEventError {
    match error {
        UsageWriteError::Driver(error) => TransactionEventError::Driver(error),
        UsageWriteError::Corrupt(error) => {
            TransactionEventError::Domain(SandboxStoreError::Corrupt(error))
        }
        UsageWriteError::IdentityMismatch | UsageWriteError::StateWriteMiss => {
            TransactionEventError::Domain(SandboxStoreError::Conflict)
        }
    }
}

// formal: blocked — Pass the original Usage indexes through the MongoDB startup schema recorder. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
pub(super) async fn ensure_indexes(
    store: &MongoSandboxStore,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(&store.sandbox_usage, usage_persistence::state_indexes())
        .await
        .map_err(|error| layer2_core::StoreError::Unavailable(format!("usage index: {error}")))?;
    crate::store::schema::startup_indexes(
        &store.sandbox_usage_events,
        usage_persistence::event_indexes(),
    )
    .await
    .map_err(|error| {
        layer2_core::StoreError::Unavailable(format!("usage event indexes: {error}"))
    })?;
    Ok(())
}

// formal: blocked — Apply the versioned MongoDB state encoder and original error mapping. | sandbox_usage_aborted_lifecycle_transaction_cannot_leave_billable_usage
pub(super) fn state_document(state: &SandboxUsage) -> Result<Document, SandboxStoreError> {
    usage_record_codec::state_document(state, DOCUMENT_SCHEMA_VERSION)
        .map_err(SandboxStoreError::Corrupt)
}

// formal: blocked — Apply the versioned MongoDB event encoder and original initial delivery fields. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
pub(super) fn event_document(event: &UsageEvent) -> Result<Document, SandboxStoreError> {
    usage_record_codec::event_document(event, DOCUMENT_SCHEMA_VERSION)
        .map_err(SandboxStoreError::Corrupt)
}

// formal: blocked — Apply the MongoDB state codec and the verified usage_state_matches binding. | sandbox_usage_aborted_lifecycle_transaction_cannot_leave_billable_usage
pub(super) fn read_state(document: &Document) -> Result<SandboxUsage, SandboxStoreError> {
    usage_record_codec::read_state(document, DOCUMENT_SCHEMA_VERSION)
        .map_err(SandboxStoreError::Corrupt)
}

// formal: blocked — Apply the MongoDB ledger codec and the verified usage_event_matches binding. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
pub(super) fn read_event(document: &Document) -> Result<UsageEvent, SandboxStoreError> {
    usage_record_codec::read_event(document, DOCUMENT_SCHEMA_VERSION)
        .map_err(SandboxStoreError::Corrupt)
}

// formal: no decision — Borrow the real canonical lifecycle sequence and append timestamp.
fn usage_event_source(event: &SandboxEvent) -> UsageSourceEvent<'_> {
    UsageSourceEvent {
        seq: event.seq,
        at: &event.appended_at,
    }
}

// formal: blocked — Project the actual Layer 2 event tag for Usage's proved lifecycle decoder admission. | lifecycle_decoder_projects_actual_layer2_access_tags
fn lifecycle_decoder(
    event: &SandboxEvent,
    access_only: bool,
) -> Result<LifecycleDecoder, TransactionEventError> {
    let tag = match &event.kind {
        SandboxEventKind::ServiceAccessRevised { .. } => UsageEventTag::AccessRevision,
        _ => UsageEventTag::Other,
    };
    usage_lifecycle_admission(access_only, tag)
        .ok_or(TransactionEventError::Domain(SandboxStoreError::Conflict))
}

// formal: blocked — Read the exact retained Sandbox through the original MongoDB session before calling the proved lifecycle observation. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
pub(super) async fn lifecycle_event(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    event: &SandboxEvent,
    expected_revision: Option<u64>,
) -> Result<(), TransactionEventError> {
    let document = store
        .sandboxes
        .find_one(doc! {"_id":event.sandbox_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(TransactionEventError::Driver)?
        .ok_or(TransactionEventError::Domain(SandboxStoreError::NotFound))?;
    lifecycle_event_for_document(store, session, &document, event, expected_revision)
        .await
        .map(|_| ())
}

// formal: blocked — Apply the ordinary MongoDB decoder and capture port around the proved usage_expected_source rule. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
pub(super) async fn lifecycle_event_for_document(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    event: &SandboxEvent,
    expected_revision: Option<u64>,
) -> Result<Sandbox, TransactionEventError> {
    lifecycle_event_from_document(store, session, document, event, expected_revision, false).await
}

// formal: blocked — Apply Usage's proved access revision admission before the special MongoDB decoder and ledger write. | mongo_hot_scope_requires_matching_restart_attachment_and_meters_settled_fence
pub(super) async fn lifecycle_event_for_access_grant_document(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    event: &SandboxEvent,
    expected_revision: Option<u64>,
) -> Result<(), TransactionEventError> {
    lifecycle_event_from_document(store, session, document, event, expected_revision, true)
        .await
        .map(|_| ())
}

// formal: blocked — Supply the original MongoDB Sandbox decoder, verified event source and report capture port. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
async fn lifecycle_event_from_document(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    document: &Document,
    event: &SandboxEvent,
    expected_revision: Option<u64>,
    access_only: bool,
) -> Result<Sandbox, TransactionEventError> {
    let sandbox = match lifecycle_decoder(event, access_only)? {
        LifecycleDecoder::Ordinary => super::sandboxes::read_sandbox(document),
        LifecycleDecoder::AccessGrant => {
            super::agent_access_requests::grant::read_sandbox_for_access_grant(document)
        }
    }
    .map_err(TransactionEventError::Domain)?;
    let recorded = usage_persistence(store)
        .record_lifecycle(
            session,
            &Observation::from(&sandbox),
            usage_event_source(event),
            expected_revision,
            None,
        )
        .await
        .map_err(usage_write_error)?;
    capture_observation(store, session, &sandbox, recorded).await?;
    Ok(sandbox)
}

// formal: blocked — Call the existing MongoDB capture port only after the proved metering rules produce an event. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
async fn capture_observation(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    recorded: Option<(SandboxUsage, UsageEvent)>,
) -> Result<Option<UsageEvent>, TransactionEventError> {
    let Some((state, event)) = recorded else {
        return Ok(None);
    };
    if let Some(capture) = &store.usage_capture {
        capture.record(session, &state, &event, sandbox).await?;
    }
    Ok(Some(event))
}

// formal: blocked — Forward the original MongoDB collections and Sandbox observation to the proved source-watermark dispatch. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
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
}

// formal: blocked — Preserve the MongoDB session, optional prefetched record and capture after the proved usage_needs_rebaseline dispatch. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
#[allow(clippy::too_many_arguments)]
async fn record_observation(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
    expected_source: (u64, u64),
    mode: impl Into<UsageObservation>,
    prefetched: Option<Option<Document>>,
) -> Result<Option<UsageEvent>, TransactionEventError> {
    let recorded = usage_persistence(store)
        .record(
            session,
            &Observation::from(sandbox),
            source_seq,
            at,
            expected_source,
            || mode.into(),
            prefetched,
        )
        .await
        .map_err(usage_write_error)?;
    capture_observation(store, session, sandbox, recorded).await
}

// formal: blocked — Preserve the original caller-owned MongoDB collections and bind the actual pre-write source coordinates. | sandbox_usage_checkpoint_and_multi_event_phase_preserve_watermarks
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
    let persistence = UsagePersistence {
        states: collections.0,
        events: collections.1,
        version: DOCUMENT_SCHEMA_VERSION,
    };
    persistence
        .record(
            session,
            &Observation::from(sandbox),
            source_seq,
            at,
            expected_source,
            || mode.into(),
            None,
        )
        .await
        .map_err(usage_write_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_types::{SandboxId, SubjectId};
    use layer2_core::sandbox::{RuntimeBinding, SandboxServiceGrant, SandboxServiceScopeRevision};

    #[test]
    fn lifecycle_decoder_projects_actual_layer2_access_tags() {
        let at = "2023-11-14T22:13:20Z";
        let event = |kind| SandboxEvent {
            sandbox_id: SandboxId("sbx_fixture".into()),
            seq: 2,
            appended_at: at.into(),
            kind,
        };
        let revised = event(SandboxEventKind::ServiceAccessRevised {
            scope: Box::new(SandboxServiceScopeRevision {
                revision: 2,
                services: vec![],
                connection: None,
                authorized_by: SubjectId::new("owner-fixture"),
                authorized_at: at.into(),
                credential_generation_floor: 1,
                runtime: RuntimeBinding {
                    boot_id: Some("boot-fixture".into()),
                    runtime_id: "runtime-fixture".into(),
                    runtime_version: "version-fixture".into(),
                    provision_generation: Some(1),
                    bound_at: at.into(),
                },
                runtime_services: vec![],
            }),
        });
        let granted = event(SandboxEventKind::ServiceAccessGranted {
            grant: SandboxServiceGrant {
                services: vec![],
                authorized_by: SubjectId::new("owner-fixture"),
                authorized_at: at.into(),
                credential_generation_floor: 1,
            },
        });
        let ordinary = event(SandboxEventKind::CredentialChanged { key_generation: 2 });

        assert!(matches!(lifecycle_decoder(&revised, true), Ok(LifecycleDecoder::AccessGrant)));
        for event in [&granted, &ordinary] {
            assert!(matches!(lifecycle_decoder(event, true), Err(TransactionEventError::Domain(SandboxStoreError::Conflict))));
        }
        for event in [&revised, &granted, &ordinary] {
            assert!(matches!(lifecycle_decoder(event, false), Ok(LifecycleDecoder::Ordinary)));
        }
    }
}
