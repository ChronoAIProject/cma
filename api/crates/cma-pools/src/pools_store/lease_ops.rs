//! Monotonic fenced lease acquisition and renewal helpers for `warm_pool_targets_v2`.
//!
//! Guarantees that `op_fence` never decreases even after a prior operation settles
//! and clears `op_lease` to `null` (preserving `last_op_fence` across operations).

use std::{future::Future, pin::Pin};

use cma_kit_mongo::integer::signed_value;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use super::{op_lease_bson::encode_pool_op_lease, op_lease_policy::PoolOpLeaseFieldError};
use crate::{
    claim_cleanup_policy::pool_write_matched,
    plan_pool_lease_cas, pool_lease_successor, pool_lease_write_step,
    warm_pool::{PoolOpLease, WarmPoolStatus},
    PoolLeaseFenceReadback, PoolLeasePredecessor, PoolLeaseRevision, PoolLeaseWriteStep,
};

/// Observed lease coordinates of one target in the caller's session.
#[derive(Clone, Copy)]
pub struct PoolLeaseTarget<'a> {
    pub pool_id: &'a str,
    pub status: WarmPoolStatus,
    pub revision: u64,
    pub last_op_fence: u64,
    pub held_fence: Option<u64>,
}

/// Result of the target lease compare-and-swap.
#[derive(Debug, PartialEq, Eq)]
pub enum PoolLeaseCasOutcome {
    Applied { fence: u64 },
    Superseded,
    StaleFence,
}

/// Extra target fields written by the lease CAS and its revision policy.
pub struct PoolLeaseUpdate {
    pub fields: Document,
    pub bump_revision: bool,
}

/// Render the shared guard with the exact predecessor coordinates.
pub type PoolLeaseFilter<E> = fn(&str, Option<u64>, &str, Document) -> Result<Document, E>;

/// One read of the fence held by the observed predecessor.
pub type PoolLeaseReadback<'a, E> =
    Pin<Box<dyn Future<Output = Result<PoolLeaseFenceReadback, E>> + Send + 'a>>;

/// Borrow the actual collection and session only when a missed CAS needs a readback.
pub type PoolLeaseReadFence<E> = for<'a> fn(
    &'a Collection<Document>,
    &'a mut ClientSession,
    &'a str,
    u64,
) -> PoolLeaseReadback<'a, E>;

/// Atomically install `next_lease` with a fence strictly exceeding both the current
/// `op_lease.op_fence` and durable `last_op_fence`, applying any additional `$set`/`$inc`
/// mutation fields in the same compare-and-swap update.
// formal: blocked — Store the successor fence and leave the CAS in the caller's session. | mongodb::ClientSession and BSON | pool_lease_successor sets the next fence and pool_op_lease_fences selects its stored fields. | cma store::warm_pools_v2::tests::release_admin_txn_tests::a_resize_successor_clears_its_predecessors_reconcile_failure_in_the_same_cas
pub async fn install_monotonic_pool_lease<E>(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: PoolLeaseTarget<'_>,
    mut next_lease: PoolOpLease,
    mut update: PoolLeaseUpdate,
    admission_filter: PoolLeaseFilter<E>,
    read_fence: PoolLeaseReadFence<E>,
) -> Result<(PoolLeaseCasOutcome, PoolOpLease), E>
where
    E: From<mongodb::error::Error> + From<PoolOpLeaseFieldError>,
{
    let next_fence = pool_lease_successor(current.last_op_fence, current.held_fence)
        .ok_or(PoolOpLeaseFieldError("op_fence_overflow"))?;
    next_lease.op_fence = next_fence;
    update
        .fields
        .insert("op_lease", encode_pool_op_lease(&next_lease)?);
    let outcome = apply_monotonic_fence_cas(
        targets,
        tx,
        current,
        next_fence,
        update,
        admission_filter,
        read_fence,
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
// formal: blocked — Clear the lease and store the successor fence in the caller's session. | mongodb::ClientSession and BSON | pool_lease_successor sets the next durable fence. | cma store::warm_pools_v2::tests::release_admin_txn_tests::a_resize_successor_clears_its_predecessors_reconcile_failure_in_the_same_cas
pub async fn clear_pool_lease_and_advance_fence<E>(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: PoolLeaseTarget<'_>,
    mut update: PoolLeaseUpdate,
    admission_filter: PoolLeaseFilter<E>,
    read_fence: PoolLeaseReadFence<E>,
) -> Result<PoolLeaseCasOutcome, E>
where
    E: From<mongodb::error::Error> + From<PoolOpLeaseFieldError>,
{
    let next_fence = pool_lease_successor(current.last_op_fence, current.held_fence)
        .ok_or(PoolOpLeaseFieldError("op_fence_overflow"))?;
    update.fields.insert("op_lease", Bson::Null);
    apply_monotonic_fence_cas(
        targets,
        tx,
        current,
        next_fence,
        update,
        admission_filter,
        read_fence,
    )
    .await
}

// formal: blocked — Execute the target CAS and its readback in the original session. | mongodb::ClientSession and BSON | plan_pool_lease_cas selects the predecessor and revision. pool_lease_write_step determines the outcome from the actual match count and readback. | cma store::warm_pools_v2::tests::release_admin_txn_tests::a_resize_successor_clears_its_predecessors_reconcile_failure_in_the_same_cas
async fn apply_monotonic_fence_cas<E>(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: PoolLeaseTarget<'_>,
    next_fence: u64,
    update: PoolLeaseUpdate,
    admission_filter: PoolLeaseFilter<E>,
    read_fence: PoolLeaseReadFence<E>,
) -> Result<PoolLeaseCasOutcome, E>
where
    E: From<mongodb::error::Error> + From<PoolOpLeaseFieldError>,
{
    let PoolLeaseUpdate {
        mut fields,
        bump_revision,
    } = update;
    let next_fence_i64 = signed_value(next_fence).ok_or(PoolOpLeaseFieldError("op_fence"))?;

    let plan = plan_pool_lease_cas(
        current.last_op_fence,
        current.held_fence,
        current.revision,
        bump_revision,
    );
    let (expected_fence, predicate) = match plan.predecessor {
        PoolLeasePredecessor::Held(held) => (Some(held), Document::new()),
        PoolLeasePredecessor::Unfenced => (
            None,
            doc! {
                "$or": [
                    { "last_op_fence": { "$exists": false } },
                    { "last_op_fence": 0_i64 },
                ]
            },
        ),
        PoolLeasePredecessor::Durable(fence) => (
            None,
            doc! { "last_op_fence": signed_value(fence).ok_or(PoolOpLeaseFieldError("last_op_fence"))? },
        ),
    };
    let filter = admission_filter(
        current.pool_id,
        expected_fence,
        current.status.as_str(),
        predicate,
    )?;

    fields.insert("last_op_fence", next_fence_i64);
    match plan.revision {
        PoolLeaseRevision::Keep => {}
        PoolLeaseRevision::Set(revision) => {
            fields.insert("revision", revision);
        }
        PoolLeaseRevision::Overflow => return Err(PoolOpLeaseFieldError("revision").into()),
    }
    let result = targets
        .update_one(filter, doc! { "$set": fields })
        .session(&mut *tx)
        .await?;
    let mut readback = None;
    loop {
        match pool_lease_write_step(result.matched_count, plan.predecessor, readback) {
            PoolLeaseWriteStep::Applied => {
                return Ok(PoolLeaseCasOutcome::Applied { fence: next_fence });
            }
            PoolLeaseWriteStep::ReadHeldFence(expected) => {
                readback = Some(read_fence(targets, tx, current.pool_id, expected).await?);
            }
            PoolLeaseWriteStep::Superseded => return Ok(PoolLeaseCasOutcome::Superseded),
            PoolLeaseWriteStep::StaleFence => return Ok(PoolLeaseCasOutcome::StaleFence),
        }
    }
}

/// Renew an unexpired incumbent lease in place without advancing `op_fence`.
// formal: blocked — Use the original guarded lease filter and publish an exact matched write. | mongodb::ClientSession and BSON | pool_write_matched fixes the accepted count. | cma store::warm_pools_v2::tests::release_admin_txn_tests::lane_bootstrap_staging_preemption_promotion_and_expiry_work_atomically
pub async fn renew_pool_lease_in_place<E>(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: PoolLeaseTarget<'_>,
    renewed: &PoolOpLease,
    now_ms: i64,
    admission_filter: PoolLeaseFilter<E>,
) -> Result<bool, E>
where
    E: From<mongodb::error::Error>,
{
    let filter = admission_filter(
        current.pool_id,
        Some(renewed.op_fence),
        current.status.as_str(),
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
    Ok(pool_write_matched(result.matched_count))
}
