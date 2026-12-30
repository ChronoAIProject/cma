//! Recipient authority and the document revision share one durable transaction.
use crate::document_artifacts::{DocumentError, StoredDocument};
use cma_types::SubjectId;
use mongodb::{
    bson::Document,
    options::{ReadConcern, WriteConcern},
    Collection,
};

// formal: blocked — MongoDocumentHooks::fence_recipient and ClientSession supply the atomic recipient and CAS outcomes. grant_write binds erasure to the CAS result and grant_retry rejects unknown commit results. Uuid::new_v4 and Tokio supply retry delay.
pub(super) async fn exchange(
    hooks: &dyn super::MongoDocumentHooks,
    rows: &Collection<Document>,
    expected: u64,
    record: &StoredDocument,
    encoded: Document,
    recipient: &SubjectId,
) -> Result<bool, DocumentError> {
    let expected = i64::try_from(expected).map_err(|_| DocumentError::Corrupt)?;
    let database = rows.client().database(&rows.namespace().db);
    let jitter = uuid::Uuid::new_v4().as_u128() as u64;
    for attempt in crate::rules::mongo_write::document_attempts() {
        if attempt > 0 {
            let delay =
                (10_u64 << (attempt - 1).min(3)) + (jitter.rotate_left(attempt as u32) & 15);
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
            let erasing = hooks.fence_recipient(&database,recipient,&mut session).await?;
            if erasing {
                return Ok::<_,mongodb::error::Error>(crate::rules::grant_write(erasing, 0));
            }
            let result = rows.replace_one(super::write_plan::document_filter(crate::rules::mongo_write::document_cas(&record.metadata.id, &record.metadata.owner_subject, expected)),encoded.clone()).session(&mut session).await?;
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
                if error.contains_label("TransientTransactionError") {
                    continue;
                }
                return Err(DocumentError::Unavailable);
            }
        };
        match hooks.commit_guarded(&mut session).await {
            Ok(()) => return Ok(matched),
            // An unknown commit can already have persisted the grant receipt.
            // The exact operation key reconciles it; never repeat its effects.
            Err(error) => crate::rules::grant_retry(
                error.contains_label("UnknownTransactionCommitResult"),
                error.contains_label("TransientTransactionError"),
            )?,
        }
    }
    Err(DocumentError::Conflict)
}
