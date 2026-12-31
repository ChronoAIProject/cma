//! Bind the shared publication to the application's write batch.
#[cfg(test)]
use super::transaction_scope::TransactionIdentity;
use crate::store::{
    agent_log_integrity::TransactionLogError,
    native_retirement_action::bulk_batch::{
        raw_doc_to_exact_document, RetirementWriteBatch, WriteCheck, WriteErrorClass,
    },
    sandbox_transactions::ApplyError,
};
#[cfg(test)]
use crate::store::{
    agents::agent_replacement_fields,
    sandbox_mongo::{commit_transaction, CommitOutcome, MongoSandboxStore},
};
use cma_core_store::agent_log_segments::writer_commit as shared;
#[cfg(test)]
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
#[cfg(test)]
use mongodb::ClientSession;
use mongodb::{
    bson::{Document, RawDocumentBuf},
    Namespace,
};

#[cfg(test)]
pub(in crate::store) use shared::persist;
pub(in crate::store) use shared::{
    plan_persist_writes, prepare, publish_captured, publish_existing, publish_prepared,
    AggregateUpdate, PublicationInput, Recorded,
};
#[cfg(test)]
pub(in crate::store) type PreparedPublication = shared::PreparedPublication<TransactionIdentity>;

/// Queue on the caller's own retirement batch.
// formal: no decision — Bind the original batch and its queue functions.
pub(in crate::store) fn queued(
    batch: &mut RetirementWriteBatch,
) -> shared::QueuedWrites<'_, RetirementWriteBatch> {
    shared::QueuedWrites {
        batch,
        insert_row,
        insert,
        update,
        replace,
        put_proof,
    }
}

// formal: no decision — Queue the exact bytes of one log row.
fn insert_row(
    batch: &mut RetirementWriteBatch,
    rows: Namespace,
    row: &RawDocumentBuf,
) -> Result<(), TransactionLogError> {
    let document = raw_doc_to_exact_document(row).map_err(|error| match error {
        ApplyError::Domain(error) => TransactionLogError::Domain(error),
        ApplyError::Driver(error) => TransactionLogError::Driver(error),
    })?;
    insert(batch, rows, document);
    Ok(())
}

// formal: no decision — Queue one insert with the log's error class.
fn insert(batch: &mut RetirementWriteBatch, rows: Namespace, document: Document) {
    batch.push_insert(rows, document, WriteErrorClass::SegmentedLog);
}

// formal: no decision — Queue one update that must match one row.
fn update(batch: &mut RetirementWriteBatch, rows: Namespace, filter: Document, update: Document) {
    let class = WriteErrorClass::SegmentedLog;
    batch.push_update_one(rows, filter, update, false, WriteCheck::MatchedOne, class);
}

// formal: no decision — Queue one replacement that must match one row.
fn replace(batch: &mut RetirementWriteBatch, rows: Namespace, filter: Document, row: Document) {
    let class = WriteErrorClass::SegmentedLog;
    batch.push_replace_one(rows, filter, row, false, WriteCheck::MatchedOne, class);
}

// formal: no decision — Queue the proof as a replacement or a first row.
fn put_proof(batch: &mut RetirementWriteBatch, rows: Namespace, filter: Document, proof: Document) {
    let check = WriteCheck::MatchedOneOrUpserted;
    batch.push_replace_one(rows, filter, proof, true, check, WriteErrorClass::Default);
}

#[cfg(test)]
#[path = "writer_persist_tests.rs"]
mod tests;
