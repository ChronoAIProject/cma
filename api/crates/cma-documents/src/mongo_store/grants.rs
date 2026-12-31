//! Recipient authority and the document revision share one durable transaction.
use crate::document_artifacts::{DocumentError, StoredDocument};
use cma_types::SubjectId;
use crate::rules::{
    grant_recipient_standing,
    mongo_quota::grant_retry_delay,
    mongo_write::{
        document_attempts, document_write_action, grant_selector, DocumentWriteAction, WriteFailure,
    },
};
use super::write_plan::document_filter;
use mongodb::{
    bson::Document,
    error::{TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    options::{ReadConcern, WriteConcern},
    Collection,
};

// formal: blocked — MongoDocumentHooks::fence_recipient and ClientSession supply the atomic recipient and CAS outcomes. grant_recipient_standing gates the CAS, grant_write checks the exact match, document_write_action selects commit or abort, and grant_retry refuses an unknown commit. document_attempts and grant_retry_delay select the attempt schedule. grant_selector binds the recipient and exact metadata selector.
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
            if let Err(refusal) = grant_recipient_standing(erasing) {
                return Ok::<_, mongodb::error::Error>(Err(refusal));
            }
            let result = rows.replace_one(document_filter(plan.document),encoded.clone()).session(&mut session).await?;
            Ok(crate::rules::grant_write(erasing, result.matched_count))
        }.await;
        let staged = match result {
            Ok(outcome) => outcome.map_err(WriteFailure::Domain),
            Err(error) => Err(WriteFailure::Driver {
                confirmed_retry: error.contains_label(TRANSIENT_TRANSACTION_ERROR),
            }),
        };
        match document_write_action(staged) {
            DocumentWriteAction::Commit => {}
            DocumentWriteAction::AbortAndReturn(outcome) => {
                let _ = hooks.abort_guarded(&mut session).await;
                return outcome;
            }
            DocumentWriteAction::AbortAndRetry => {
                let _ = hooks.abort_guarded(&mut session).await;
                continue;
            }
        }
        match hooks.commit_guarded(&mut session).await {
            Ok(()) => return Ok(true),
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
