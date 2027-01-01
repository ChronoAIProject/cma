//! Route observed batch write outcomes before checking per-owner receipts.

use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("batch_write_spec.rs");

/// A partial match permits fallback only after a definite transaction abort.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RenewalBatchReceipt<Leases> {
    Committed(Leases),
    PartialMatchAborted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BatchWritePlan<Leases> {
    Apply(Leases),
    CheckPartialFallback,
    CheckUnconfirmedObservation,
    Reject(OwnershipError),
    ContainTimedOut,
}

/// A commit can apply only its acknowledged receipts. A partial abort must
/// recheck readiness before fallback. An unavailable reply can only request
/// observation. A deadline or definitive error has its own custody result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_write_plan_result(receipt, result)))]
pub fn batch_write_plan<Leases>(
    receipt: Option<Result<RenewalBatchReceipt<Leases>, OwnershipError>>,
) -> BatchWritePlan<Leases> {
    match receipt {
        Some(Ok(RenewalBatchReceipt::Committed(leases))) => BatchWritePlan::Apply(leases),
        Some(Ok(RenewalBatchReceipt::PartialMatchAborted)) => BatchWritePlan::CheckPartialFallback,
        Some(Err(OwnershipError::Unavailable(_))) => BatchWritePlan::CheckUnconfirmedObservation,
        Some(Err(error)) => BatchWritePlan::Reject(error),
        None => BatchWritePlan::ContainTimedOut,
    }
}

/// Every submitted owner needs exactly one receipt before any leases can
/// be extended. The caller separately checks the actual owner identities.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_receipt_count_result(owners, received, distinct, result)))]
pub fn batch_receipt_count_matches(owners: usize, received: usize, distinct: usize) -> bool {
    owners == received && owners == distinct
}
