//! The planned writes of a retirement take the rows of an Agent log publication.

use mongodb::{
    bson::{Document, RawDocumentBuf},
    Namespace,
};

use super::{QueuedWrites, TransactionLogError};
use crate::sandbox_transactions::{
    retirement_writes::{
        raw_doc_to_exact_document, RetirementWriteBatch, WriteCheck, WriteErrorClass,
    },
    ApplyError,
};

// formal: blocked — Keep the error of a row that has no exact copy. | Rust enum | One target for each error. | agent_log_segments::writer_commit::planned_writes::tests::an_error_keeps_its_kind
fn log_error(error: ApplyError) -> TransactionLogError {
    match error {
        ApplyError::Domain(error) => TransactionLogError::Domain(error),
        ApplyError::Driver(error) => TransactionLogError::Driver(error),
    }
}

/// Queue on the caller's own retirement batch.
// formal: no decision — Bind the original batch and its queue functions.
pub fn queued(batch: &mut RetirementWriteBatch) -> QueuedWrites<'_, RetirementWriteBatch> {
    QueuedWrites {
        batch,
        insert_row,
        insert,
        update,
        replace,
        put_proof,
    }
}

// formal: blocked — Queue the exact bytes of one log row. | BSON | The copy has its own rule. | retirement_writes::a_publication_queues_its_rows_in_the_error_class_of_the_log
fn insert_row(
    batch: &mut RetirementWriteBatch,
    rows: Namespace,
    row: &RawDocumentBuf,
) -> Result<(), TransactionLogError> {
    let document = raw_doc_to_exact_document(row).map_err(log_error)?;
    insert(batch, rows, document);
    Ok(())
}

// formal: blocked — Queue one insert with the log's error class. | MongoDB write model | No choice here. | retirement_writes::a_publication_queues_its_rows_in_the_error_class_of_the_log
fn insert(batch: &mut RetirementWriteBatch, rows: Namespace, document: Document) {
    batch.push_insert(rows, document, WriteErrorClass::SegmentedLog);
}

// formal: blocked — Queue one update that must match one row. | MongoDB write model | No choice here. | retirement_writes::a_publication_queues_its_rows_in_the_error_class_of_the_log
fn update(batch: &mut RetirementWriteBatch, rows: Namespace, filter: Document, update: Document) {
    let class = WriteErrorClass::SegmentedLog;
    batch.push_update_one(rows, filter, update, false, WriteCheck::MatchedOne, class);
}

// formal: blocked — Queue one replacement that must match one row. | MongoDB write model | No choice here. | retirement_writes::a_publication_queues_its_rows_in_the_error_class_of_the_log
fn replace(batch: &mut RetirementWriteBatch, rows: Namespace, filter: Document, row: Document) {
    let class = WriteErrorClass::SegmentedLog;
    batch.push_replace_one(rows, filter, row, false, WriteCheck::MatchedOne, class);
}

// formal: blocked — Queue the proof as a replacement or a first row. | MongoDB write model | No choice here. | retirement_writes::a_publication_queues_its_rows_in_the_error_class_of_the_log
fn put_proof(batch: &mut RetirementWriteBatch, rows: Namespace, filter: Document, proof: Document) {
    let check = WriteCheck::MatchedOneOrUpserted;
    batch.push_replace_one(rows, filter, proof, true, check, WriteErrorClass::Default);
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::store::SandboxStoreError;

    #[test]
    fn an_error_keeps_its_kind() {
        assert!(matches!(
            log_error(ApplyError::Domain(SandboxStoreError::Conflict)),
            TransactionLogError::Domain(SandboxStoreError::Conflict)
        ));
        let error = mongodb::error::Error::custom("fixture");
        let TransactionLogError::Driver(error) = log_error(ApplyError::Driver(error)) else {
            panic!("expected the driver error");
        };
        assert_eq!(error.get_custom::<&str>(), Some(&"fixture"));
    }
}
