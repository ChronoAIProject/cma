//! Concrete refusal evidence shared at the sandbox boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub mod capacity;

pub use capacity::RuntimeCapacityReason;

/// A native claim readiness observation that carries no replacement authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum NativeClaimGuardReason {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("readiness deadline reached after a validated pending observation")
    )]
    Pending,
    #[cfg_attr(not(verus_keep_ghost), error("readiness deadline reached"))]
    TimedOut,
    #[cfg_attr(not(verus_keep_ghost), error("runtime pod is unschedulable"))]
    Unschedulable,
    #[cfg_attr(not(verus_keep_ghost), error("runtime container is in CrashLoopBackOff"))]
    CrashLoop,
    #[cfg_attr(not(verus_keep_ghost), error("runtime container cannot start"))]
    ContainerBlocked,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("runtime container restarted during readiness observation")
    )]
    Restarting,
    #[cfg_attr(not(verus_keep_ghost), error("runtime Pod or Sandbox is terminal or being removed"))]
    Inactive,
}

/// Exact image-contract admission failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[cfg_attr(
    not(verus_keep_ghost),
    error("runtime image {image} has contract label {found:?}; expected exactly {expected}")
)]
pub struct RuntimeContractMismatch {
    pub image: String,
    pub expected: String,
    pub found: Option<String>,
}

/// An error reported while validating supervisor wire values.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum WireValueError {
    #[cfg_attr(not(verus_keep_ghost), error("runtime rejected request: {0}"))]
    Rejected(String),
    #[cfg_attr(not(verus_keep_ghost), error("runtime unavailable: {0}"))]
    Unavailable(String),
}
