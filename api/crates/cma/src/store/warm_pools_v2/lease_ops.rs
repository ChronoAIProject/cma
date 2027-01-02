//! Adapt the legacy target row and shared guarded writes to Pools lease storage.

use cma_am_mongo_primitives::guarded::{
    check_fence, lifecycle_admission_filter, FenceCheck, PreemptionOutcome,
};
use cma_pools::{
    PoolLeaseCasOutcome, PoolLeaseFenceReadback, PoolLeaseReadback, PoolLeaseTarget,
    PoolLeaseUpdate, PoolOpLeaseFieldError,
};
use layer2_core::warm_pool::PoolOpLease;
use mongodb::{bson::Document, ClientSession, Collection};

use super::{WarmPoolTargetDoc, WarmPoolV2StoreError};

impl From<PoolOpLeaseFieldError> for WarmPoolV2StoreError {
    // formal: no decision — Preserve the exact invalid field.
    fn from(error: PoolOpLeaseFieldError) -> Self {
        Self::Invalid(error.0)
    }
}

// formal: no decision — Forward the existing shared MongoDB predicate and its error.
fn admission_filter(
    pool_id: &str,
    expected_fence: Option<u64>,
    status: &str,
    predicate: Document,
) -> Result<Document, WarmPoolV2StoreError> {
    Ok(lifecycle_admission_filter(
        pool_id,
        expected_fence,
        status,
        predicate,
    )?)
}

// formal: no decision — Defer the shared fence read until Pools supplies the same borrowed session.
fn read_held_fence<'a>(
    targets: &'a Collection<Document>,
    session: &'a mut ClientSession,
    pool_id: &'a str,
    expected_fence: u64,
) -> PoolLeaseReadback<'a, WarmPoolV2StoreError> {
    Box::pin(async move {
        let checked = check_fence(targets, session, pool_id, expected_fence).await?;
        Ok(fence_readback(checked))
    })
}

// formal: blocked — Expose the exact guarded readback to the lease write step. | cma_am_mongo_primitives::guarded::FenceCheck and cma_pools::PoolLeaseFenceReadback | Each foreign variant keeps its own meaning. | store::warm_pools_v2::lease_ops::tests::held_fence_readback_preserves_every_raw_variant
fn fence_readback(checked: FenceCheck) -> PoolLeaseFenceReadback {
    match checked {
        FenceCheck::Current => PoolLeaseFenceReadback::Current,
        FenceCheck::Superseded => PoolLeaseFenceReadback::Superseded,
        FenceCheck::StaleFence => PoolLeaseFenceReadback::StaleFence,
    }
}

// formal: no decision — Keep the observed fields of the same target row.
fn target(row: &WarmPoolTargetDoc) -> PoolLeaseTarget<'_> {
    PoolLeaseTarget {
        pool_id: &row.target.pool_id,
        status: row.target.status,
        revision: row.revision,
        last_op_fence: row.last_op_fence,
        held_fence: row.target.op_lease.as_ref().map(|lease| lease.op_fence),
    }
}

// formal: blocked — Publish each Pools CAS result as its corresponding legacy result. | cma_pools::PoolLeaseCasOutcome and cma_am_mongo_primitives::guarded::PreemptionOutcome | Compare all foreign variants and preserve the exact Applied fence. | store::warm_pools_v2::lease_ops::tests::preemption_outcome_preserves_each_verdict_and_full_fence
fn preemption_outcome(outcome: PoolLeaseCasOutcome) -> PreemptionOutcome {
    match outcome {
        PoolLeaseCasOutcome::Applied { fence } => PreemptionOutcome::Applied { fence },
        PoolLeaseCasOutcome::Superseded => PreemptionOutcome::Superseded,
        PoolLeaseCasOutcome::StaleFence => PreemptionOutcome::StaleFence,
    }
}

// formal: no decision — Forward the original lease, mutation fields and session to Pools.
pub(super) async fn install_monotonic_pool_lease(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: &WarmPoolTargetDoc,
    next_lease: PoolOpLease,
    extra_set: Document,
    bump_revision: bool,
) -> Result<(PreemptionOutcome, PoolOpLease), WarmPoolV2StoreError> {
    let (outcome, lease) = cma_pools::install_monotonic_pool_lease(
        targets,
        tx,
        target(current),
        next_lease,
        PoolLeaseUpdate {
            fields: extra_set,
            bump_revision,
        },
        admission_filter,
        read_held_fence,
    )
    .await?;
    Ok((preemption_outcome(outcome), lease))
}

// formal: no decision — Forward the observed row, mutation fields and session to Pools.
pub(super) async fn clear_pool_lease_and_advance_fence(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: &WarmPoolTargetDoc,
    extra_set: Document,
    bump_revision: bool,
) -> Result<PreemptionOutcome, WarmPoolV2StoreError> {
    let outcome = cma_pools::clear_pool_lease_and_advance_fence(
        targets,
        tx,
        target(current),
        PoolLeaseUpdate {
            fields: extra_set,
            bump_revision,
        },
        admission_filter,
        read_held_fence,
    )
    .await?;
    Ok(preemption_outcome(outcome))
}

// formal: no decision — Forward the original lease renewal to Pools in the same session.
pub(super) async fn renew_pool_lease_in_place(
    targets: &Collection<Document>,
    tx: &mut ClientSession,
    current: &WarmPoolTargetDoc,
    renewed: &PoolOpLease,
    now_ms: i64,
) -> Result<bool, WarmPoolV2StoreError> {
    cma_pools::renew_pool_lease_in_place(
        targets,
        tx,
        target(current),
        renewed,
        now_ms,
        admission_filter,
    )
    .await
}

#[cfg(test)]
mod tests {
    use std::mem::discriminant;

    use super::*;

    #[test]
    fn held_fence_readback_preserves_every_raw_variant() {
        for (raw, expected) in [
            (FenceCheck::Current, PoolLeaseFenceReadback::Current),
            (FenceCheck::Superseded, PoolLeaseFenceReadback::Superseded),
            (FenceCheck::StaleFence, PoolLeaseFenceReadback::StaleFence),
        ] {
            assert_eq!(discriminant(&fence_readback(raw)), discriminant(&expected));
        }
    }

    #[test]
    fn preemption_outcome_preserves_each_verdict_and_full_fence() {
        assert_eq!(
            preemption_outcome(PoolLeaseCasOutcome::Applied {
                fence: 9_007_199_254_740_997
            }),
            PreemptionOutcome::Applied {
                fence: 9_007_199_254_740_997
            },
        );
        assert_eq!(
            preemption_outcome(PoolLeaseCasOutcome::Superseded),
            PreemptionOutcome::Superseded,
        );
        assert_eq!(
            preemption_outcome(PoolLeaseCasOutcome::StaleFence),
            PreemptionOutcome::StaleFence,
        );
    }
}
