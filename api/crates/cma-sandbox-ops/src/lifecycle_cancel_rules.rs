//! Qualify an owner-scoped cancellation before durable settlement and readback.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_cancel_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleCancelAdmission {
    MissingFence,
    Unavailable,
    Cancel,
}

/// Rule — Cancellation must have the original creation fence and an available
/// terminal settlement writer. The optional flag is observed only for a fenced row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_cancel_admission_rule(fenced_availability, result)))]
pub fn lifecycle_cancel_admission(fenced_availability: Option<bool>) -> LifecycleCancelAdmission {
    match fenced_availability {
        None => LifecycleCancelAdmission::MissingFence,
        Some(false) => LifecycleCancelAdmission::Unavailable,
        Some(true) => LifecycleCancelAdmission::Cancel,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleCancelSettlement {
    ReadBack,
    AllocationStarted,
    Unavailable,
}

/// Rule — Only confirmed settlement re-reads the operation. A Store error
/// and a definitive allocation refusal retain different public outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_cancel_settlement_rule(raw, result)))]
pub fn lifecycle_cancel_settlement<E>(raw: Result<bool, E>) -> LifecycleCancelSettlement {
    match raw {
        Ok(true) => LifecycleCancelSettlement::ReadBack,
        Ok(false) => LifecycleCancelSettlement::AllocationStarted,
        Err(_) => LifecycleCancelSettlement::Unavailable,
    }
}
