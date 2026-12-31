//! Fence a Document and its reclaim obligation in one majority transaction.
use super::hooks::commit_state;
use super::{mongo::MongoDocumentStore, quota};
use crate::document_artifacts::{digest, DocumentError, DocumentTombstone, StoredDocument};
use cma_am_mongo_primitives::transactions::is_confirmed_body_retry;
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::ReadConcern,
    ClientSession,
};

use crate::rules::{
    commit_action, confirm_deletion_marker, deletion_obligation_fields, tombstone_snapshot,
    CommitAction, DeletionActivation, TombstoneSnapshot, UncertainCommit,
};

use crate::rules::mongo_write::{
    document_attempts, document_cas, document_write_action, owner_fence, tombstone_version,
    write_failure, DocumentWriteAction, OwnerFenceGuard, WriteFailure, TOMBSTONE_VERSION,
};
use super::write_plan::{document_filter, owner_update};

// formal: blocked — mongodb::bson::serialize_to_bson supplies the two persisted payloads. deletion_audit_identity checks the original document and revision, and SHA-256 supplies the audit owner hash after validating both typed records.
pub fn encode(
    tombstone: &DocumentTombstone,
    audit: &StoredDocument,
) -> Result<Document, DocumentError> {
    tombstone.validate()?;
    audit.validate()?;
    crate::rules::deletion_audit_identity(
        &audit.metadata,
        &digest(audit.metadata.owner_subject.as_bytes()),
        &tombstone.receipt.id,
        &tombstone.owner_hash,
        tombstone.expected_revision,
    )?;
    let data = mongodb::bson::serialize_to_bson(tombstone).map_err(|_| DocumentError::Corrupt)?;
    let retained = mongodb::bson::serialize_to_bson(audit).map_err(|_| DocumentError::Corrupt)?;
    Ok(doc! {
        "_id": &tombstone.receipt.id,
        "document_schema_version": TOMBSTONE_VERSION,
        "deletion": data,
        "audit_owner_subject": &audit.metadata.owner_subject,
        "audit": retained,
    })
}

// formal: blocked — mongodb::bson::deserialize_from_bson decodes both payloads. tombstone_version selects the schema before BSON Document equality against encode checks the index and payload frame.
pub fn decode_audit(
    row: &Document,
) -> Result<Option<(DocumentTombstone, StoredDocument)>, DocumentError> {
    if !tombstone_version(row.get_i64("document_schema_version").ok()) {
        return Ok(None);
    }
    let tombstone: DocumentTombstone = mongodb::bson::deserialize_from_bson(
        row.get("deletion").ok_or(DocumentError::Corrupt)?.clone(),
    )
    .map_err(|_| DocumentError::Corrupt)?;
    let audit: StoredDocument = mongodb::bson::deserialize_from_bson(
        row.get("audit").ok_or(DocumentError::Corrupt)?.clone(),
    )
    .map_err(|_| DocumentError::Corrupt)?;
    if row != &encode(&tombstone, &audit)? {
        return Err(DocumentError::Corrupt);
    }
    Ok(Some((tombstone, audit)))
}

// formal: no decision — Project the tombstone from the decoded audit pair.
pub(super) fn decode(row: &Document) -> Result<Option<DocumentTombstone>, DocumentError> {
    Ok(decode_audit(row)?.map(|(tombstone, _)| tombstone))
}

// formal: no decision — Format the reclaim obligation key.
pub(super) fn obligation_id(owner_hash: &str, document_id: &str) -> String {
    format!("deletion:{owner_hash}:{document_id}")
}

// formal: blocked — BSON Document accessors supply typed activation fields to deletion_obligation_fields and doc! encodes the original receipt and activation identity.
pub(super) fn obligation(
    tombstone: &DocumentTombstone,
    activation: &Document,
) -> Result<Document, DocumentError> {
    let fields = deletion_obligation_fields(
        snapshot_fields(tombstone),
        DeletionActivation {
            version: activation.get_i64("document_schema_version").ok(),
            kind: activation.get_str("kind").ok(),
            phase: activation.get_str("phase").ok(),
            inventory_sha256: activation.get_str("inventory_sha256").ok(),
            activation_id: activation.get_str("activation_id").ok(),
            baseline_rows: activation.get_i64("baseline_rows").ok(),
            next_row: activation.get_i64("next_row").ok(),
        },
    )?;
    Ok(doc! {
        "_id": obligation_id(fields.owner_hash, fields.document_id),
        "document_schema_version": fields.version,
        "kind": fields.kind,
        "owner_hash": fields.owner_hash,
        "document_id": fields.document_id,
        "request_hash": fields.request_hash,
        "revision": fields.revision as i64,
        "deleted_at": fields.deleted_at,
        "activation_id": fields.activation_id,
        "inventory_sha256": fields.inventory_sha256,
    })
}

// formal: blocked — mongodb::Collection::find_one returns the row for the supplied ID. The BSON tombstone decoder supplies its type and validation result.
pub(super) async fn tombstone(
    store: &MongoDocumentStore,
    id: &str,
) -> Result<Option<DocumentTombstone>, DocumentError> {
    match store
        .rows
        .find_one(doc! {"_id": id})
        .max_time(quota::IO)
        .await
        .map_err(quota::unavailable)?
    {
        Some(row) => decode(&row),
        None => Ok(None),
    }
}

// formal: blocked — SHA-256 observes the owner for deletion_writer, and the tombstone validator reads its timestamp. deletion_revision_bound limits the BSON revision before tokio::time::timeout runs the transaction.
pub(super) async fn delete(
    store: &MongoDocumentStore,
    owner: &str,
    prior: &DocumentTombstone,
) -> Result<bool, DocumentError> {
    crate::rules::deletion_writer(&prior.owner_hash, &digest(owner.as_bytes()))?;
    prior.validate()?;
    crate::rules::deletion_revision_bound(prior.receipt.revision)?;
    tokio::time::timeout(quota::IO, delete_bounded(store, owner, prior))
        .await
        .map_err(|_| DocumentError::Unavailable)?
}

// formal: blocked — MongoDocumentHooks::start_transaction, abort_guarded and commit_transaction provide the driver outcomes. document_attempts bounds the loop, write_failure and document_write_action select the exact abort and retry, and commit_action directs an uncertain commit to snapshot reconciliation.
async fn delete_bounded(
    store: &MongoDocumentStore,
    owner: &str,
    prior: &DocumentTombstone,
) -> Result<bool, DocumentError> {
    let ledger = store.quota(true).rows;
    for _ in document_attempts() {
        let mut session = store
            .rows
            .client()
            .start_session()
            .await
            .map_err(quota::unavailable)?;
        match store.hooks.start_transaction(&mut session).await {
            Ok(()) => {}
            Err(error) => {
                write_failure(WriteFailure::Driver { confirmed_retry: is_confirmed_body_retry(&error) })?;
                continue;
            }
        }
        let staged = write(store, &ledger, owner, prior, &mut session).await;
        let observation = staged.map_err(|error| match error {
            WriteError::Driver(error) => WriteFailure::Driver {
                confirmed_retry: is_confirmed_body_retry(&error),
            },
            WriteError::Domain(error) => WriteFailure::Domain(error),
        });
        match document_write_action(observation) {
            DocumentWriteAction::Commit => {}
            DocumentWriteAction::AbortAndReturn(result) => {
                let _ = store.hooks.abort_guarded(&mut session).await;
                return result;
            }
            DocumentWriteAction::AbortAndRetry => {
                let _ = store.hooks.abort_guarded(&mut session).await;
                continue;
            }
        }
        let state = commit_state(store.hooks.commit_transaction(&mut session).await);
        match commit_action(state, UncertainCommit::Reconcile, true)? {
            CommitAction::Return(applied) => return Ok(applied),
            CommitAction::Retry => continue,
            CommitAction::Reconcile => {
                let time = session.operation_time().ok_or(DocumentError::Unavailable)?;
                return reconcile(store, &ledger, prior, time).await;
            }
        }
    }
    Err(DocumentError::Unavailable)
}

// formal: blocked — MongoDB start_session with snapshot_time and Collection::find_one supply the same-snapshot rows. deletion_obligation_fields binds the required marker, tombstone_snapshot checks every decoded receipt field, and BSON Document equality supplies the complete marker match to confirm_deletion_marker.
async fn reconcile(
    store: &MongoDocumentStore,
    ledger: &mongodb::Collection<Document>,
    prior: &DocumentTombstone,
    time: Timestamp,
) -> Result<bool, DocumentError> {
    let mut snapshot = store
        .rows
        .client()
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(quota::unavailable)?;
    let current = store
        .rows
        .find_one(doc! {"_id": &prior.receipt.id})
        .read_concern(ReadConcern::snapshot())
        .session(&mut snapshot)
        .await
        .map_err(quota::unavailable)?
        .ok_or(DocumentError::Unavailable)?;
    let activation = ledger
        .find_one(doc! {"_id": quota::STATE})
        .read_concern(ReadConcern::snapshot())
        .session(&mut snapshot)
        .await
        .map_err(quota::unavailable)?
        .ok_or(DocumentError::Unavailable)?;
    let marker = obligation(prior, &activation)?;
    let observed = decode(&current)?;
    let checked = tombstone_snapshot(
        snapshot_fields(prior),
        observed.as_ref().map(snapshot_fields),
    )?;
    let observed_marker = ledger
        .find_one(doc! {"_id": &marker["_id"]})
        .read_concern(ReadConcern::snapshot())
        .session(&mut snapshot)
        .await
        .map_err(quota::unavailable)?;
    confirm_deletion_marker(checked, observed_marker.as_ref() == Some(&marker))
}

// formal: no decision — Borrow the six decoded tombstone fields for exact snapshot comparison.
fn snapshot_fields(tombstone: &DocumentTombstone) -> TombstoneSnapshot<'_> {
    TombstoneSnapshot {
        id: &tombstone.receipt.id,
        owner_hash: &tombstone.owner_hash,
        request_hash: &tombstone.request_hash,
        expected_revision: tombstone.expected_revision,
        deleted_revision: tombstone.receipt.revision,
        deleted_at: &tombstone.receipt.deleted_at,
    }
}

// formal: blocked — MongoDB find_one, update_one, replace_one and insert_one run in the supplied ClientSession. deletion_obligation_fields requires a ready activation before any write. owner_fence and document_cas bind the selectors, and deletion_fence requires an exact owner match and a successful revision CAS before the marker insertion.
async fn write(
    store: &MongoDocumentStore,
    ledger: &mongodb::Collection<Document>,
    owner: &str,
    prior: &DocumentTombstone,
    session: &mut ClientSession,
) -> Result<bool, WriteError> {
    let activation = ledger
        .find_one(doc! {"_id": quota::STATE})
        .session(&mut *session)
        .await?
        .ok_or(DocumentError::Unavailable)?;
    let marker = obligation(prior, &activation)?;
    let owner_id = quota::owner_id(&prior.owner_hash);
    let owner_row = ledger
        .find_one(doc! {"_id": &owner_id})
        .session(&mut *session)
        .await?
        .ok_or(DocumentError::Corrupt)?;
    quota::validate_row(&owner_row, "owner")?;
    crate::rules::deletion_slot(quota::number(&owner_row, "documents")?)?;
    let document = ledger
        .find_one(doc! {"_id": format!("document:{}:{}", prior.owner_hash, prior.receipt.id)})
        .session(&mut *session)
        .await?
        .ok_or(DocumentError::Corrupt)?;
    quota::validate_row(&document, "document")?;
    let guard = OwnerFenceGuard::Deletion(owner_row.get_i64("fence").map_err(|_| DocumentError::Corrupt)?);
    let (selector, increment) = owner_update(owner_fence(&prior.owner_hash, guard));
    let fenced = ledger.update_one(selector, increment).session(&mut *session).await?;
    crate::rules::deletion_fence(fenced.matched_count, false, 0)?;
    let filter = document_filter(document_cas(&prior.receipt.id, owner, prior.expected_revision as i64));
    let Some(live) = store
        .rows
        .find_one(filter.clone())
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    let audit = super::mongo::decode(&live)?;
    let replacement = encode(prior, &audit)?;
    let result = store
        .rows
        .replace_one(filter, replacement)
        .session(&mut *session)
        .await?;
    if !crate::rules::deletion_fence(fenced.matched_count, true, result.matched_count)? {
        return Ok(false);
    }
    ledger
        .insert_one(marker)
        .session(&mut *session)
        .await?;
    Ok(true)
}

enum WriteError {
    Driver(mongodb::error::Error),
    Domain(DocumentError),
}
impl From<mongodb::error::Error> for WriteError {
    // formal: no decision — Wrap the supplied value in its corresponding error or recipient type.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}
impl From<DocumentError> for WriteError {
    // formal: no decision — Wrap the supplied value in its corresponding error or recipient type.
    fn from(error: DocumentError) -> Self {
        Self::Domain(error)
    }
}
