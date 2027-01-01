//! Drain a target after its candidate pointer is withdrawn in the same transaction.

use std::{future::Future, pin::Pin};

use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use serde::de::DeserializeOwned;

use super::{
    lane_release_bson::decode_pool_lane_release, pool_bson_fields_policy::pool_signed_bson_field,
    target_bson::decode_pool_target,
};
use crate::{
    claim_cleanup_policy::pool_write_matched,
    reconcile_pool_policy::{
        plan_candidate_withdrawal, plan_withdrawn_candidate_drain, CandidateWithdrawal,
    },
    warm_pool::{WarmPoolLane, WarmPoolStatus, LANE_RELEASE_ACTIVE_STATUS},
};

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

/// The lane, candidate and exact authority presented to the withdrawal transaction.
#[derive(Clone, Copy)]
pub struct PoolCandidateWithdrawal<'a> {
    pub lane: WarmPoolLane,
    pub expected_release_seq: Option<u64>,
    pub expected_lane_fence: Option<u64>,
    pub pool_id: &'a str,
    pub require_expired: bool,
    pub now_ms: i64,
}

/// Preserve the caller's original guarded write and its typed refusal.
pub type FencedCandidateWithdrawal<E> = for<'a> fn(
    &'a Collection<Document>,
    &'a mut ClientSession,
    &'a str,
    u64,
    Document,
) -> Pin<Box<dyn Future<Output = Result<(), E>> + Send + 'a>>;

/// The first refusal from the lane lookup or the withdrawal's writes.
#[derive(Debug, thiserror::Error)]
pub enum PoolLaneWithdrawalError<E> {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid pool lane or target field {0}")]
    Invalid(&'static str),
    #[error("the pool lane is missing")]
    MissingLane,
    #[error("the fenced candidate withdrawal was refused")]
    Fenced(E),
}

/// Withdraw the admitted lane's candidate and drain the same target in the caller's snapshot.
// formal: blocked — Read the original lane and apply the admitted withdrawal and drain in one session. | MongoDB session and the caller's guarded primitive | plan_candidate_withdrawal selects the exact authority, pool_write_matched preserves a missed sequence write, and drain_withdrawn_native_candidate retains the original target fence. | lane_candidate_withdrawal_and_drain_share_the_caller_session
pub async fn withdraw_native_lane_candidate<Configuration, Binding, E>(
    lanes: &Collection<Document>,
    targets: &Collection<Document>,
    session: &mut ClientSession,
    request: PoolCandidateWithdrawal<'_>,
    write_fenced: FencedCandidateWithdrawal<E>,
) -> Result<bool, PoolLaneWithdrawalError<E>>
where
    Configuration: DeserializeOwned,
    Binding: DeserializeOwned,
{
    let lane_id = request.lane.as_str();
    let raw_lane = lanes
        .find_one(doc! {"_id": lane_id})
        .session(&mut *session)
        .await?
        .ok_or(PoolLaneWithdrawalError::MissingLane)?;
    let lane = decode_pool_lane_release(&raw_lane)
        .map_err(|error| PoolLaneWithdrawalError::Invalid(error.0))?;
    let mutation = doc! {"$set": {"candidate": Bson::Null, "updated_at_ms": request.now_ms}};
    match plan_candidate_withdrawal(
        Some(&lane.release),
        request.expected_release_seq,
        request.expected_lane_fence,
        request.pool_id,
        request.require_expired,
        request.now_ms,
    ) {
        CandidateWithdrawal::InvalidId
        | CandidateWithdrawal::ReadLane
        | CandidateWithdrawal::Refuse => return Ok(false),
        CandidateWithdrawal::Fenced(fence) => {
            write_fenced(lanes, &mut *session, lane_id, fence, mutation)
                .await
                .map_err(PoolLaneWithdrawalError::Fenced)?;
        }
        CandidateWithdrawal::AtReleaseSequence(release_seq) => {
            let sequence = pool_signed_bson_field(release_seq, "release_seq")
                .map_err(|error| PoolLaneWithdrawalError::Invalid(error.0))?;
            let updated = lanes
                .update_one(
                    doc! {
                        "_id": lane_id,
                        "status": LANE_RELEASE_ACTIVE_STATUS,
                        "release_seq": sequence,
                        "candidate.pool_id": request.pool_id,
                    },
                    mutation,
                )
                .session(&mut *session)
                .await?;
            if !pool_write_matched(updated.matched_count) {
                return Ok(false);
            }
        }
    }
    drain_withdrawn_native_candidate::<Configuration, Binding>(
        targets,
        session,
        request.pool_id,
        request.now_ms,
    )
    .await
    .map_err(|error| match error {
        PoolCandidateDrainError::Mongo(error) => PoolLaneWithdrawalError::Mongo(error),
        PoolCandidateDrainError::Invalid(field) => PoolLaneWithdrawalError::Invalid(field),
    })?;
    Ok(true)
}
