use crate::store::sandbox_mongo::{
    is_duplicate_key, signed, unsigned, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::{event_document, TransactionEventError};

pub(in crate::store) enum Metering<'a> {
    Created,
    Unchanged,
    Transition(&'a Sandbox),
    AccessGrant,
    Reopen(Option<Document>),
    Retirement(
        &'a Sandbox,
        layer2_core::sandbox_usage::RetirementUsageLimits,
    ),
}

pub(in crate::store) async fn append_and_meter(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox_id: &SandboxId,
    appended_at: String,
    kind: SandboxEventKind,
    metering: Metering<'_>,
) -> Result<SandboxEvent, TransactionEventError> {
    let (metering, receipt) = match metering {
        Metering::Reopen(receipt) => (Metering::Unchanged, receipt),
        metering => (metering, None),
    };
    let (event, document) =
        append_event(store, session, sandbox_id, appended_at, kind, receipt).await?;
    let revision = match &metering {
        Metering::Transition(before) | Metering::Retirement(before, _) => {
            if &before.id != sandbox_id {
                return Err(TransactionEventError::Domain(SandboxStoreError::Conflict));
            }
            before.revision
        }
        _ => document
            .get_i64("revision")
            .ok()
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| {
                TransactionEventError::Domain(SandboxStoreError::Corrupt(
                    "invalid Sandbox revision".into(),
                ))
            })?,
    };
    match metering {
        Metering::Retirement(_, limits) => {
            Box::pin(crate::store::sandbox_usage::retirement::record(
                store, session, &document, &event, revision, limits,
            ))
            .await?;
        }
        Metering::AccessGrant => {
            crate::store::sandbox_usage::lifecycle_event_for_access_grant_document(
                store, session, &document, &event, revision,
            )
            .await?;
        }
        Metering::Created
        | Metering::Unchanged
        | Metering::Transition(_)
        | Metering::Reopen(..) => {
            if matches!(metering, Metering::Created)
                && (event.seq != 1 || !matches!(&event.kind, SandboxEventKind::Created))
            {
                return Err(TransactionEventError::Domain(SandboxStoreError::Conflict));
            }
            crate::store::sandbox_usage::lifecycle_event_for_document(
                store, session, &document, &event, revision,
            )
            .await?;
        }
    }
    Ok(event)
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
    previous_revision: u64,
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
        previous_revision,
        prefetched_usage,
    )
    .await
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
