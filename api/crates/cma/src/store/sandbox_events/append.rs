use crate::store::sandbox_mongo::{
    is_duplicate_key, signed, unsigned, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::{event_document, TransactionEventError};

pub(in crate::store) async fn append_in_transaction(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
) -> Result<SandboxEvent, TransactionEventError> {
    append_with_receipt(store, session, sandbox_id, appended_at, kind, None).await
}

/// Append and meter a lifecycle event against the revision replaced in this transaction.
// formal: blocked — Meter the new event sequence against the supplied predecessor revision on the caller session. | MongoDB session | Forward the exact replaced revision on the caller session to the event and Usage writer, which uses cma_usage::sandbox_usage::observe for a matching watermark. | store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::commit_tests::pause_takeover_preserves_suspend_authority_and_publishes_one_terminal_event
pub(in crate::store) async fn append_after_revision_in_transaction(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
    previous_revision: u64,
) -> Result<SandboxEvent, TransactionEventError> {
    append_metered(
        store,
        session,
        sandbox_id,
        appended_at,
        kind,
        None,
        Some(previous_revision),
    )
    .await
}

fn is_sequence_duplicate_key(error: &mongodb::error::Error) -> bool {
    use mongodb::error::ErrorKind;
    if is_duplicate_key(error) {
        return true;
    }
    match error.kind.as_ref() {
        ErrorKind::InsertMany(batch) => batch
            .write_errors
            .as_ref()
            .is_some_and(|writes| writes.iter().any(|write| write.code == 11_000)),
        ErrorKind::BulkWrite(batch) => batch
            .write_errors
            .values()
            .any(|write| write.code == 11_000),
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::store) async fn append_after_sandbox_update(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    aggregate: &Document,
    sandbox_id: &SandboxId,
    first_seq: u64,
    appended_at: &str,
    kinds: Vec<SandboxEventKind>,
    prefetched_usage: Option<Option<Document>>,
) -> Result<Sandbox, TransactionEventError> {
    if kinds.is_empty() {
        return Err(TransactionEventError::Domain(
            SandboxStoreError::SequenceConflict,
        ));
    }
    crate::store::work_schema::require(aggregate)
        .map_err(SandboxStoreError::Corrupt)
        .map_err(TransactionEventError::Domain)?;
    let mut events = Vec::with_capacity(kinds.len());
    let mut documents = Vec::with_capacity(kinds.len());
    for (offset, kind) in kinds.into_iter().enumerate() {
        let seq = first_seq
            .checked_add(offset as u64)
            .ok_or(TransactionEventError::Domain(
                SandboxStoreError::SequenceConflict,
            ))?;
        let event = SandboxEvent {
            sandbox_id: sandbox_id.clone(),
            seq,
            appended_at: appended_at.to_owned(),
            kind,
        };
        documents.push(event_document(&event).map_err(TransactionEventError::Domain)?);
        events.push(event);
    }
    let map_duplicate = |error: mongodb::error::Error| {
        if is_sequence_duplicate_key(&error) {
            TransactionEventError::Domain(SandboxStoreError::SequenceConflict)
        } else {
            TransactionEventError::Driver(error)
        }
    };
    if documents.len() == 1 {
        store
            .sandbox_events
            .insert_one(documents.pop().expect("single sandbox event"))
            .session(&mut *session)
            .await
            .map_err(map_duplicate)?;
    } else {
        store
            .sandbox_events
            .insert_many(documents)
            .ordered(true)
            .session(&mut *session)
            .await
            .map_err(map_duplicate)?;
    }
    crate::store::sandbox_usage::lifecycle_events_for_document_with_usage(
        store,
        session,
        aggregate,
        &events,
        None,
        prefetched_usage,
    )
    .await
}

/// Append a validated grant revision using its scoped usage reader.
pub(in crate::store) async fn append_access_grant_in_transaction(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
) -> Result<SandboxEvent, TransactionEventError> {
    if !matches!(&kind, SandboxEventKind::ServiceAccessRevised { .. }) {
        return Err(TransactionEventError::Domain(SandboxStoreError::Conflict));
    }
    let (event, document) =
        append_event(store, session, sandbox_id, appended_at, kind, None).await?;
    crate::store::sandbox_usage::lifecycle_event_for_access_grant_document(
        store, session, &document, &event, None,
    )
    .await?;
    Ok(event)
}

pub(in crate::store) async fn append_with_receipt(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
    receipt: Option<Document>,
) -> Result<SandboxEvent, TransactionEventError> {
    append_metered(store, session, sandbox_id, appended_at, kind, receipt, None).await
}

// formal: blocked — Meter the exact event written on the caller session using its expected Usage revision. | MongoDB session | Feed the exact saved event and aggregate to the Usage writer on the same session. It uses cma_usage::sandbox_usage::observe for a matching watermark. | store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::commit_tests::pause_takeover_preserves_suspend_authority_and_publishes_one_terminal_event
async fn append_metered(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
    receipt: Option<Document>,
    previous_revision: Option<u64>,
) -> Result<SandboxEvent, TransactionEventError> {
    let (event, document) =
        append_event(store, session, sandbox_id, appended_at, kind, receipt).await?;
    crate::store::sandbox_usage::lifecycle_event_for_document(
        store,
        session,
        &document,
        &event,
        previous_revision,
    )
    .await?;
    Ok(event)
}

async fn append_event(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
    receipt: Option<Document>,
) -> Result<(SandboxEvent, Document), TransactionEventError> {
    let aggregate = store
        .sandboxes
        .find_one(crate::store::work_schema::query(doc! {
            "_id": sandbox_id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        }))
        .session(&mut *session)
        .await
        .map_err(TransactionEventError::Driver)?
        .ok_or(TransactionEventError::Domain(SandboxStoreError::NotFound))?;
    crate::store::work_schema::require(&aggregate)
        .map_err(SandboxStoreError::Corrupt)
        .map_err(TransactionEventError::Domain)?;
    let previous = aggregate
        .get_i64("last_seq")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        .and_then(|seq| unsigned(seq, "sandbox event sequence").map_err(SandboxStoreError::Corrupt))
        .map_err(TransactionEventError::Domain)?;
    let seq = previous
        .checked_add(1)
        .ok_or(TransactionEventError::Domain(
            SandboxStoreError::SequenceConflict,
        ))?;
    let advanced = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(doc! {
                "_id": sandbox_id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "last_seq": signed(previous, "sandbox event sequence")
                    .map_err(SandboxStoreError::Corrupt)
                    .map_err(TransactionEventError::Domain)?,
            }),
            doc! { "$set": { "last_seq": signed(seq, "sandbox event sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(TransactionEventError::Domain)? } },
        )
        .session(&mut *session)
        .await
        .map_err(TransactionEventError::Driver)?;
    if advanced.matched_count != 1 {
        return Err(TransactionEventError::Domain(
            SandboxStoreError::SequenceConflict,
        ));
    }
    let event = SandboxEvent {
        sandbox_id: sandbox_id.clone(),
        seq,
        appended_at,
        kind,
    };
    let mut document = event_document(&event).map_err(TransactionEventError::Domain)?;
    if let Some(receipt) = receipt {
        document.insert("retained_reopen_receipt", receipt);
    }
    store
        .sandbox_events
        .insert_one(document)
        .session(&mut *session)
        .await
        .map_err(|error| {
            if is_duplicate_key(&error) {
                TransactionEventError::Domain(SandboxStoreError::SequenceConflict)
            } else {
                TransactionEventError::Driver(error)
            }
        })?;
    Ok((event, aggregate))
}
