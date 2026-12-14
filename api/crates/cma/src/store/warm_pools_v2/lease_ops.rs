//! Monotonic fenced lease acquisition and renewal helpers for `warm_pool_targets_v2`.
//!
//! Guarantees that `op_fence` never decreases even after a prior operation settles
//! and clears `op_lease` to `null` (preserving `last_op_fence` across operations).

use cma_am_mongo_primitives::guarded::{
    check_fence, lifecycle_admission_filter, FenceCheck, PreemptionOutcome,
};
use layer2_core::warm_pool::PoolOpLease;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use super::{
    documents::{encode_op_lease, signed_u64, WarmPoolTargetDoc},
    WarmPoolV2StoreError,
};

/// Atomically install `next_lease` with a fence strictly exceeding both the current
/// `op_lease.op_fence` and durable `last_op_fence`, applying any additional `$set`/`$inc`
/// mutation fields in the same compare-and-swap update.
pub(super) async fn install_monotonic_pool_lease(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: &WarmPoolTargetDoc,
    mut next_lease: PoolOpLease,
    mut extra_set: Document,
    bump_revision: bool,
) -> Result<(PreemptionOutcome, PoolOpLease), WarmPoolV2StoreError> {
    let incumbent_fence = current.target.op_lease.as_ref().map(|l| l.op_fence);
    let next_fence = next_monotonic_fence(current, incumbent_fence)?;
    next_lease.op_fence = next_fence;
    extra_set.insert("op_lease", encode_op_lease(&next_lease)?);
    let outcome = apply_monotonic_fence_cas(
        targets,
        tx,
        current,
        incumbent_fence,
        next_fence,
        extra_set,
        bump_revision,
    )
    .await?;
    Ok((outcome, next_lease))
}

/// Atomically clear any incumbent `op_lease` and advance `last_op_fence` strictly
/// past both `current.last_op_fence` and any incumbent `op_lease.op_fence`.
///
/// Used by admin ingress mutations so an HTTP-handling replica fences superseded
/// in-flight reconciles without holding a foreign `op_lease` that would stall the
/// shard owner for `PoolOpLease::LEASE_DURATION`.
pub(super) async fn clear_pool_lease_and_advance_fence(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: &WarmPoolTargetDoc,
    mut extra_set: Document,
    bump_revision: bool,
) -> Result<PreemptionOutcome, WarmPoolV2StoreError> {
    let incumbent_fence = current.target.op_lease.as_ref().map(|l| l.op_fence);
    let next_fence = next_monotonic_fence(current, incumbent_fence)?;
    extra_set.insert("op_lease", Bson::Null);
    apply_monotonic_fence_cas(
        targets,
        tx,
        current,
        incumbent_fence,
        next_fence,
        extra_set,
        bump_revision,
    )
    .await
}

fn next_monotonic_fence(
    current: &WarmPoolTargetDoc,
    incumbent_fence: Option<u64>,
) -> Result<u64, WarmPoolV2StoreError> {
    let floor = current.last_op_fence.max(incumbent_fence.unwrap_or(0));
    floor
        .checked_add(1)
        .ok_or(WarmPoolV2StoreError::Invalid("op_fence_overflow"))
}

async fn apply_monotonic_fence_cas(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: &WarmPoolTargetDoc,
    incumbent_fence: Option<u64>,
    next_fence: u64,
    mut extra_set: Document,
    bump_revision: bool,
) -> Result<PreemptionOutcome, WarmPoolV2StoreError> {
    let next_fence_i64 = signed_u64(next_fence, "op_fence")?;

    let predicate = match incumbent_fence {
        Some(_) => Document::new(),
        None if current.last_op_fence == 0 => doc! {
            "$or": [
                { "last_op_fence": { "$exists": false } },
                { "last_op_fence": 0_i64 },
            ]
        },
        None => doc! { "last_op_fence": signed_u64(current.last_op_fence, "last_op_fence")? },
    };
    let filter = lifecycle_admission_filter(
        &current.target.pool_id,
        incumbent_fence,
        current.target.status.as_str(),
        predicate,
    )?;

    extra_set.insert("last_op_fence", next_fence_i64);
    if bump_revision {
        extra_set.insert(
            "revision",
            super::documents::next_revision(current.revision)?,
        );
    }
    let result = targets
        .update_one(filter, doc! { "$set": extra_set })
        .session(&mut *tx)
        .await?;
    if result.matched_count == 1 {
        return Ok(PreemptionOutcome::Applied { fence: next_fence });
    }
    let outcome = match incumbent_fence {
        Some(expected) => {
            match check_fence(targets, tx, &current.target.pool_id, expected).await? {
                FenceCheck::StaleFence => PreemptionOutcome::StaleFence,
                FenceCheck::Current | FenceCheck::Superseded => PreemptionOutcome::Superseded,
            }
        }
        None => PreemptionOutcome::Superseded,
    };
    Ok(outcome)
}

/// Renew an unexpired incumbent lease in place without advancing `op_fence`.
pub(super) async fn renew_pool_lease_in_place(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: &WarmPoolTargetDoc,
    renewed: &PoolOpLease,
    now_ms: i64,
) -> Result<bool, WarmPoolV2StoreError> {
    let filter = lifecycle_admission_filter(
        &current.target.pool_id,
        Some(renewed.op_fence),
        current.target.status.as_str(),
        doc! { "op_lease.op_id": &renewed.op_id, "op_lease.owner_member": &renewed.owner_member },
    )?;
    let result = targets
        .update_one(
            filter,
            doc! {
                "$set": {
                    "op_lease.lease_until_ms": renewed.lease_until_ms,
                    "updated_at_ms": now_ms,
                }
            },
        )
        .session(&mut *tx)
        .await?;
    Ok(result.matched_count == 1)
}
