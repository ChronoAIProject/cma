//! Drain a target after its candidate pointer is withdrawn in the same transaction.

use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use serde::de::DeserializeOwned;

use super::{pool_bson_fields_policy::pool_signed_bson_field, target_bson::decode_pool_target};
use crate::{reconcile_pool_policy::plan_withdrawn_candidate_drain, warm_pool::WarmPoolStatus};

/// Failure to read or drain the withdrawn target.
#[derive(Debug, thiserror::Error)]
pub enum PoolCandidateDrainError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid pool target field {0}")]
    Invalid(&'static str),
}

/// Drain a candidate after the caller clears its pointer in this session.
// formal: blocked — Read the withdrawn target and execute its drain on the caller's session. | mongodb::ClientSession and BSON | decode_pool_target preserves provider decoding, plan_withdrawn_candidate_drain selects the eligible status and greatest fence, and pool_signed_bson_field preserves signed storage. | withdrawn_candidate_drain_keeps_the_exact_target_and_fence
pub async fn drain_withdrawn_native_candidate<Configuration, Binding>(
    targets: &Collection<Document>,
    session: &mut ClientSession,
    pool_id: &str,
    now_ms: i64,
) -> Result<(), PoolCandidateDrainError>
where
    Configuration: DeserializeOwned,
    Binding: DeserializeOwned,
{
    let Some(raw) = targets
        .find_one(doc! {"_id": pool_id})
        .session(&mut *session)
        .await?
    else {
        return Ok(());
    };
    let decoded = decode_pool_target::<Configuration, Binding>(&raw)
        .map_err(|error| PoolCandidateDrainError::Invalid(error.0))?;
    let Some((status, fence)) = plan_withdrawn_candidate_drain(
        decoded.target.status,
        decoded.target.op_lease.as_ref().map(|lease| lease.op_fence),
        decoded.last_op_fence,
    ) else {
        return Ok(());
    };
    let stored_fence = pool_signed_bson_field(fence, "last_op_fence")
        .map_err(|error| PoolCandidateDrainError::Invalid(error.0))?;
    targets
        .update_one(
            doc! {"_id": pool_id, "status": status.as_str()},
            doc! {
                "$set": {
                    "status": WarmPoolStatus::Draining.as_str(),
                    "target_replicas": 0_i64,
                    "retire_eligible_after_ms": now_ms,
                    "op_lease": Bson::Null,
                    "last_op_fence": stored_fence,
                    "updated_at_ms": now_ms,
                },
                "$inc": {"revision": 1_i64},
            },
        )
        .session(session)
        .await?;
    Ok(())
}
