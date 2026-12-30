//! Recipient authority and the document revision share one durable transaction.
use crate::document_artifacts::{DocumentError, StoredDocument};
use cma_types::SubjectId;
use crate::rules::{
    mongo_quota::grant_retry_delay,
    mongo_write::{document_attempts, grant_selector, write_failure, WriteFailure},
};
use super::write_plan::document_filter;
use mongodb::{
    bson::Document,
    error::{TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    options::{ReadConcern, WriteConcern},
    Collection,
};

// formal: blocked — MongoDocumentHooks::fence_recipient and ClientSession supply the atomic recipient and CAS outcomes. grant_write binds erasure to the CAS result and grant_retry rejects unknown commit results. document_attempts and grant_retry_delay bind the attempt schedule to the sampled UUID. Tokio sleeps for that duration. grant_selector binds the fenced recipient and exact metadata selector.
pub(super) async fn exchange(
    hooks: &dyn super::MongoDocumentHooks,
    rows: &Collection<Document>,
    expected: u64,
    record: &StoredDocument,
    encoded: Document,
    recipient: &str,
) -> Result<bool, DocumentError> {
    let plan = grant_selector(&record.metadata, expected, recipient)?;
    let database = rows.client().database(&rows.namespace().db);
    let jitter = uuid::Uuid::new_v4().as_u128() as u64;
    let recipient = SubjectId::new(plan.recipient);
    for attempt in document_attempts() {
        if let Some(delay) = grant_retry_delay(attempt, jitter) {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
        let mut session = rows
            .client()
            .start_session()
            .await
            .map_err(|_| DocumentError::Unavailable)?;
        session
            .start_transaction()
            .read_concern(ReadConcern::snapshot())
            .write_concern(WriteConcern::majority())
            .await
            .map_err(|_| DocumentError::Unavailable)?;
        let result = async {
            hooks.open_barrier(&mut session).await?;
            let erasing = hooks.fence_recipient(&database,&recipient,&mut session).await?;
            if erasing {
                return Ok::<_,mongodb::error::Error>(crate::rules::grant_write(erasing, 0));
            }
            let result = rows.replace_one(document_filter(plan.document),encoded.clone()).session(&mut session).await?;
            Ok(crate::rules::grant_write(erasing, result.matched_count))
        }.await;
        let matched = match result {
            Ok(Ok(true)) => true,
            Ok(outcome) => {
                let _ = hooks.abort_guarded(&mut session).await;
                return outcome;
            }
            Err(error) => {
                let _ = hooks.abort_guarded(&mut session).await;
                write_failure(WriteFailure::Driver {
                    confirmed_retry: error.contains_label(TRANSIENT_TRANSACTION_ERROR),
                })?;
                continue;
            }
        };
        match hooks.commit_guarded(&mut session).await {
            Ok(()) => return Ok(matched),
            // An unknown commit can already have persisted the grant receipt.
            // The exact operation key reconciles it; never repeat its effects.
            Err(error) => crate::rules::grant_retry(
                error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
                error.contains_label(TRANSIENT_TRANSACTION_ERROR),
            )?,
        }
    }
    Err(DocumentError::Conflict)
}
