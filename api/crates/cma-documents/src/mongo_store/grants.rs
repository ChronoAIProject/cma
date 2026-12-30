//! Recipient authority and the document revision share one durable transaction.
use crate::document_artifacts::{DocumentError, StoredDocument};
use cma_types::SubjectId;
use crate::rules::{
    mongo_quota::grant_retry_delay,
    mongo_write::{
        document_write_action, grant_attempt_plan, grant_recipient_write, grant_replacement,
        grant_selector, DocumentWriteAction, GrantCommitFailure, WriteFailure,
    },
};
use super::write_plan::document_filter;
use mongodb::{
    bson::Document,
    error::{TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    options::{ReadConcern, WriteConcern},
    Collection,
};

// formal: core — MongoDocumentHooks::fence_recipient and ClientSession supply the atomic recipient and CAS outcomes. grant_recipient_write gates the replacement, grant_replacement checks its matched count. document_write_action aborts zero matches before grant_commit rejects unknown commit results. grant_attempt_plan binds exhaustion to the schedule and grant_retry_delay applies the sampled UUID. Tokio sleeps for that duration. grant_selector binds the fenced recipient and exact metadata selector. | rules::mongo_write::grant_selector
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
    let attempts = grant_attempt_plan();
    for attempt in attempts.attempts() {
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
            let replace = match grant_recipient_write(plan.document, erasing) {
                Ok(replace) => replace,
                Err(refusal) => return Ok::<_, mongodb::error::Error>(Err(refusal)),
            };
            let result = rows.replace_one(document_filter(replace.selector()), encoded.clone()).session(&mut session).await?;
            Ok(Ok(grant_replacement(replace, result.matched_count)))
        }.await;
        let staged = result
            .map_err(|error| WriteFailure::Driver {
                confirmed_retry: error.contains_label(TRANSIENT_TRANSACTION_ERROR),
            })
            .and_then(|outcome| outcome.map_err(WriteFailure::Domain));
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
        let failure = hooks.commit_guarded(&mut session).await.err().map(|error| GrantCommitFailure {
            unknown: error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
            transient: error.contains_label(TRANSIENT_TRANSACTION_ERROR),
        });
        if let Some(applied) = attempts.grant_commit(failure)? {
            return Ok(applied);
        }
    }
    Err(attempts.exhausted())
}
