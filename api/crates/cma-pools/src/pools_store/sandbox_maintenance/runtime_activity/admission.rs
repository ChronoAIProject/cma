//! Admission fences on the rows of a retained runtime activity observation.

use cma_kit_mongo::integer::signed_value;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::claim_cleanup_policy::pool_write_matched;

#[derive(Debug, thiserror::Error)]
pub enum RuntimeActivityFenceError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("the observed runtime activity row cannot be fenced")]
    Invalid,
}

/// Update the original observed row in the caller's runtime migration transaction.
// formal: blocked — Fence the exact observed activity row using its supplied collection and session. | MongoDB session, BSON type filter and signed storage | signed_value preserves both optional bounds. pool_write_matched requires one row. The original update increments only an absent or nonnegative signed fence below i64::MAX. | runtime_activity_fence_preserves_the_row_and_signed_counter_in_the_session
pub async fn fence_runtime_activity(
    collection: &Collection<Document>,
    id: &str,
    revision: Option<u64>,
    last_seq: Option<u64>,
    session: &mut ClientSession,
) -> Result<(), RuntimeActivityFenceError> {
    // Keep the increment in signed Int64 storage so an exhausted fence cannot
    // turn into an ineffective floating-point increment.
    let mut filter = doc! { "_id": id, "$or": [
        { "runtime_migration_admission_fence": { "$exists": false } },
        { "runtime_migration_admission_fence": { "$type": "long", "$gte": 0_i64, "$lt": i64::MAX } }
    ] };
    if let Some(revision) = revision {
        filter.insert(
            "revision",
            signed_value(revision).ok_or(RuntimeActivityFenceError::Invalid)?,
        );
    }
    if let Some(last_seq) = last_seq {
        filter.insert(
            "last_seq",
            signed_value(last_seq).ok_or(RuntimeActivityFenceError::Invalid)?,
        );
    }
    let updated = collection
        .update_one(
            filter,
            doc! { "$inc": { "runtime_migration_admission_fence": 1_i64 } },
        )
        .session(session)
        .await?;
    if pool_write_matched(updated.matched_count) {
        Ok(())
    } else {
        Err(RuntimeActivityFenceError::Invalid)
    }
}
