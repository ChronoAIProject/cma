//! Forward a pool controller's mutation permit request to durable storage.

use std::future::Future;

use async_trait::async_trait;

use crate::warm_pool::{PermitAdmission, PoolMutationPermit, PoolOpLease};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mutation_permit_bridge_spec.rs");

/// A request to admit one provider reconcile of `lease` on `pool_id`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct MutationRequest<'a> {
    pub pool_id: &'a str,
    pub lease: &'a PoolOpLease,
    pub permit: &'a PoolMutationPermit,
    /// How long the lease must still run at `now_ms`.
    pub margin_ms: i64,
    pub now_ms: i64,
}

/// Admission, settlement and reading of the one permit a target may record.
#[async_trait]
pub trait MutationPermitStore: Send + Sync {
    type Error: Send;

    /// Record `permit` for `lease` only while the target is Preparing, Active
    /// or Draining, names exactly that lease with `margin_ms` left at
    /// `now_ms`, carries no greater fence and records no other permit.
    async fn admit_mutation(
        &self,
        pool_id: &str,
        lease: &PoolOpLease,
        permit: &PoolMutationPermit,
        margin_ms: i64,
        now_ms: i64,
    ) -> Result<PermitAdmission, Self::Error>;

    /// Clear exactly `permit_id`; `false` when the target records another or none.
    async fn settle_mutation(&self, pool_id: &str, permit_id: &str) -> Result<bool, Self::Error>;

    /// The permit the target records, if any.
    async fn mutation_permit(
        &self,
        pool_id: &str,
    ) -> Result<Option<PoolMutationPermit>, Self::Error>;
}

// formal: core — Submit only the checked fields to the durable permit admission. | mutation_permit_bridge::permit_admission_args
pub fn admit_permit<'a, E: Send>(
    store: &'a dyn MutationPermitStore<Error = E>,
    request: &'a MutationRequest<'a>,
) -> impl Future<Output = Result<PermitAdmission, E>> + use<'a, E> {
    let (pool_id, lease, permit, margin_ms, now_ms) = permit_admission_args(request);
    store.admit_mutation(pool_id, lease, permit, margin_ms, now_ms)
}

// formal: core — Submit the checked pool and permit IDs to durable settlement. | mutation_permit_bridge::permit_settlement_args
pub fn settle_permit<'a, E: Send>(
    store: &'a dyn MutationPermitStore<Error = E>,
    pool_id: &'a str,
    permit_id: &'a str,
) -> impl Future<Output = Result<bool, E>> + use<'a, E> {
    let (pool_id, permit_id) = permit_settlement_args(pool_id, permit_id);
    store.settle_mutation(pool_id, permit_id)
}

// formal: core — Read the permit for the checked pool ID. | mutation_permit_bridge::permit_read_target
pub fn recorded_permit<'a, E: Send>(
    store: &'a dyn MutationPermitStore<Error = E>,
    pool_id: &'a str,
) -> impl Future<Output = Result<Option<PoolMutationPermit>, E>> + use<'a, E> {
    let pool_id = permit_read_target(pool_id);
    store.mutation_permit(pool_id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_admission_fields(request, result)))]
pub fn permit_admission_args<'a>(
    request: &MutationRequest<'a>,
) -> (&'a str, &'a PoolOpLease, &'a PoolMutationPermit, i64, i64) {
    (
        request.pool_id,
        request.lease,
        request.permit,
        request.margin_ms,
        request.now_ms,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_settlement_fields(pool_id, permit_id, result)))]
pub fn permit_settlement_args<'a>(pool_id: &'a str, permit_id: &'a str) -> (&'a str, &'a str) {
    (pool_id, permit_id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_read_field(pool_id, result)))]
pub fn permit_read_target(pool_id: &str) -> &str {
    pool_id
}
