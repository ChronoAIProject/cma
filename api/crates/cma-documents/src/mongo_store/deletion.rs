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
    confirm_deletion_marker, deletion_obligation_fields, tombstone_snapshot, CommitAction,
    DeletionActivation, TombstoneSnapshot,
};

use crate::rules::mongo_write::{
    deletion_after_insert, deletion_after_lookup, deletion_after_owner, deletion_after_replacement,
    deletion_attempt_plan, document_write_action, tombstone_audit, tombstone_version,
    write_failure, DeletionAttempts, DeletionWrite, DocumentAttemptPlan, DocumentWriteAction,
    WriteFailure, TOMBSTONE_VERSION,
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

// formal: core — mongodb::bson::deserialize_from_bson decodes both payloads. tombstone_version selects the schema. BSON Document equality supplies the full round trip to tombstone_audit. | rules::mongo_write::tombstone_audit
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
    let exact = row == &encode(&tombstone, &audit)?;
    tombstone_audit((tombstone, audit), exact)
}

// formal: no decision — Project the tombstone from the decoded audit pair.
pub(super) fn decode(row: &Document) -> Result<Option<DocumentTombstone>, DocumentError> {
    Ok(decode_audit(row)?.map(|(tombstone, _)| tombstone))
}

// formal: no decision — Format the reclaim obligation key.
pub(super) fn obligation_id(owner_hash: &str, document_id: &str) -> String {
    format!("deletion:{owner_hash}:{document_id}")
}

// formal: core — Project the exact tombstone and decoded activation, then encode the planned obligation with the checked signed revision. | rules::reconciliation::deletion_obligation_fields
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
    let revision = crate::rules::mongo_write::deletion_obligation_revision(fields.revision)?;
    Ok(doc! {
        "_id": obligation_id(fields.owner_hash, fields.document_id),
        "document_schema_version": fields.version,
        "kind": fields.kind,
        "owner_hash": fields.owner_hash,
        "document_id": fields.document_id,
        "request_hash": fields.request_hash,
        "revision": revision,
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

// formal: core — MongoDocumentHooks::start_transaction, abort_guarded and commit_transaction provide the driver outcomes. deletion_attempt_plan supplies the retry cap and exhaustion refusal, write_failure and document_write_action select the exact abort and retry, and deletion_commit directs an uncertain commit to snapshot reconciliation. | rules::mongo_write::document_write_action
async fn delete_bounded(
    store: &MongoDocumentStore,
    owner: &str,
    prior: &DocumentTombstone,
) -> Result<bool, DocumentError> {
    let ledger = store.quota(true).rows;
    let attempts = deletion_attempt_plan();
    for _ in attempts.attempts() {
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
        let staged = write(store, &ledger, owner, prior, &attempts, &mut session).await;
        let observation = staged.map(DeletionWrite::applied).map_err(|error| match error {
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
        match attempts.deletion_commit(state)? {
            CommitAction::Return(applied) => return Ok(applied),
            CommitAction::Retry => continue,
            CommitAction::Reconcile => {
                let time = session.operation_time().ok_or(DocumentError::Unavailable)?;
                return reconcile(store, &ledger, prior, time).await;
            }
        }
    }
    Err(attempts.exhausted())
}

// formal: blocked — MongoDB start_session with snapshot_time and Collection::find_one produce the coordinated tombstone and obligation rows. tombstone_snapshot requires every decoded field to match before the marker lookup, and confirm_deletion_marker requires exact BSON equality.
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

// formal: core — MongoDB find_one, update_one and replace_one operate in the supplied ClientSession. ready_ledger checks the activation. deletion_owner_fence binds the observed fence. The deletion plans gate the lookup, replacement, obligation and commit in order. | rules::mongo_write::deletion_after_owner
async fn write(
    store: &MongoDocumentStore,
    ledger: &mongodb::Collection<Document>,
    owner: &str,
    prior: &DocumentTombstone,
    attempts: &DocumentAttemptPlan<DeletionAttempts>,
    session: &mut ClientSession,
) -> Result<DeletionWrite, WriteError> {
    let activation = ledger
        .find_one(doc! {"_id": quota::STATE})
        .session(&mut *session)
        .await?
        .ok_or(DocumentError::Unavailable)?;
    crate::rules::mongo_write::ready_ledger(quota::ready(&activation))?;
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
    let observed_fence = owner_row.get_i64("fence").map_err(|_| DocumentError::Corrupt)?;
    let (selector, increment) = owner_update(attempts.deletion_owner_fence(&prior.owner_hash, observed_fence));
    let fenced = ledger.update_one(selector, increment).session(&mut *session).await?;
    let lookup = deletion_after_owner(
        fenced.matched_count, &prior.receipt.id, owner, prior.expected_revision,
    )?;
    let live = store.rows.find_one(document_filter(lookup.selector())).session(&mut *session).await?;
    let (replace, live) = match deletion_after_lookup(lookup, live) {
        Ok(replace) => replace,
        Err(miss) => return Ok(miss),
    };
    let audit = super::mongo::decode(&live)?;
    let replacement = encode(prior, &audit)?;
    let result = store
        .rows
        .replace_one(document_filter(replace.selector()), replacement)
        .session(&mut *session)
        .await?;
    let insert = match deletion_after_replacement(replace, result.matched_count) {
        Ok(insert) => insert,
        Err(miss) => return Ok(miss),
    };
    let inserted = ledger.insert_one(obligation(prior, &activation)?).session(&mut *session).await;
    Ok(deletion_after_insert(insert, inserted.map(|_| ()))?)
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
