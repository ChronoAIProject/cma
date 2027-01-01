//! Drive cancellation using the original owner-scoped reads and fenced writer.

use std::future::Future;

use crate::{
    lifecycle_authority_rules::{lifecycle_cancellation_settled, lifecycle_creation_granted},
    lifecycle_cancel_rules::{
        lifecycle_cancel_admission, lifecycle_cancel_settlement, LifecycleCancelAdmission,
        LifecycleCancelSettlement,
    },
};

#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleCancelError {
    Forbidden,
    NotFound,
    MissingFence,
    Unavailable,
    AllocationStarted,
}

// formal: blocked — Read the original owner-scoped operation, conditionally consult the writer configuration, perform the fenced cancellation and return only the exact unallocated failed readback. | Store and async callbacks | lifecycle_creation_granted, lifecycle_cancel_admission, lifecycle_cancellation_settled, lifecycle_cancel_settlement | lifecycle_readiness::cancellation_requires_original_fence_and_readback
pub async fn cancel_unallocated<R, F, E, Read, Cancel>(
    (own, create): (bool, bool),
    read: impl Fn() -> Read,
    fence: impl FnOnce(&R) -> Option<&F>,
    settlement_enabled: impl FnOnce() -> bool,
    cancel: impl FnOnce(R) -> Cancel,
    readback: impl FnOnce(&R) -> (&str, Option<&str>, Option<&str>),
) -> Result<R, LifecycleCancelError>
where
    Read: Future<Output = Result<Option<R>, E>>,
    Cancel: Future<Output = Result<bool, E>>,
{
    if !lifecycle_creation_granted(own, create, false, false) {
        return Err(LifecycleCancelError::Forbidden);
    }
    let record = read()
        .await
        .map_err(|_| LifecycleCancelError::Unavailable)?
        .ok_or(LifecycleCancelError::NotFound)?;
    let availability = fence(&record).map(|_| settlement_enabled());
    match lifecycle_cancel_admission(availability) {
        LifecycleCancelAdmission::MissingFence => return Err(LifecycleCancelError::MissingFence),
        LifecycleCancelAdmission::Unavailable => return Err(LifecycleCancelError::Unavailable),
        LifecycleCancelAdmission::Cancel => {}
    }
    match lifecycle_cancel_settlement(cancel(record).await) {
        LifecycleCancelSettlement::ReadBack => {}
        LifecycleCancelSettlement::AllocationStarted => {
            return Err(LifecycleCancelError::AllocationStarted);
        }
        LifecycleCancelSettlement::Unavailable => return Err(LifecycleCancelError::Unavailable),
    }
    let settled = read()
        .await
        .map_err(|_| LifecycleCancelError::Unavailable)?
        .ok_or(LifecycleCancelError::Unavailable)?;
    let (status, sandbox, agent) = readback(&settled);
    if !lifecycle_cancellation_settled(status, sandbox, agent) {
        return Err(LifecycleCancelError::Unavailable);
    }
    Ok(settled)
}
