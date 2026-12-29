//! Durable authority a reconciler must hold before its first provider mutation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_spec.rs");

use super::{PoolOpLease, POOL_LEASE_MS};
use crate::warm_pool::{WarmPoolStatus, WarmPoolTarget};

/// The lease must still run at least half its duration when the provider is called.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MIN_REMAINING_MS: i64 = POOL_LEASE_MS / 2;

/// Why an attempt no longer holds the authority to write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The durable target could not be read.
    ReadFailed,
    TargetAbsent,
    /// The retirement tombstone is written.
    Retired,
    /// Retirement owns the target and removes its provider objects.
    RetirementStarted,
    /// A later operation's fence is recorded on the target.
    FenceSuperseded,
    /// The target no longer names this lease.
    LeaseReleased,
    /// This lease ends too soon to cover the provider call.
    LeaseLapsing,
    /// Another reconcile's permit is still recorded on the target.
    MutationPending,
    /// The target refused the permit for this lease.
    AdmissionRefused,
}

impl Refusal {
    #[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures custody_refusal_label(self, tag)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadFailed => "read_failed",
            Self::TargetAbsent => "target_absent",
            Self::Retired => "retired",
            Self::RetirementStarted => "retirement_started",
            Self::FenceSuperseded => "fence_superseded",
            Self::LeaseReleased => "lease_released",
            Self::LeaseLapsing => "lease_lapsing",
            Self::MutationPending => "mutation_pending",
            Self::AdmissionRefused => "admission_refused",
        }
    }
}

/// Greatest fence named by the target's history or its current lease.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures custody_fence(last_fence, held, r)))]
pub fn current_fence(last_fence: u64, held: Option<&PoolOpLease>) -> u64 {
    let held = match held {
        Some(lease) => lease.op_fence,
        None => 0,
    };
    last_fence.max(held)
}

/// Remaining lease time on the pass clock, clamped to the signed time range.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures custody_remaining(lease_until_ms, now_ms, r)))]
pub fn remaining_ms(lease_until_ms: i64, now_ms: i64) -> i64 {
    match lease_until_ms.checked_sub(now_ms) {
        Some(value) => value,
        None if now_ms < 0 => i64::MAX,
        None => i64::MIN,
    }
}

/// Whether the remaining lease time covers a provider call.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures custody_margin(remaining, r)))]
pub fn has_provider_margin(remaining: i64) -> bool {
    remaining >= MIN_REMAINING_MS
}

/// Whether the attempt still holds the target. Retirement and superseding
/// fences take precedence over lease identity and remaining time.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures provider_write_custody(record, lease, now_ms, r)))]
pub fn decide(
    record: Option<(&WarmPoolTarget, u64)>,
    lease: &PoolOpLease,
    now_ms: i64,
) -> Result<(), Refusal> {
    let Some((target, last_fence)) = record else {
        return Err(Refusal::TargetAbsent);
    };
    match target.status {
        WarmPoolStatus::Retired => return Err(Refusal::Retired),
        WarmPoolStatus::Removing => return Err(Refusal::RetirementStarted),
        _ => {}
    }
    if current_fence(last_fence, target.op_lease.as_ref()) > lease.op_fence {
        return Err(Refusal::FenceSuperseded);
    }
    let Some(held) = &target.op_lease else {
        return Err(Refusal::LeaseReleased);
    };
    if held.op_id.as_str() != lease.op_id.as_str() || held.op_fence != lease.op_fence {
        return Err(Refusal::LeaseReleased);
    }
    if !has_provider_margin(remaining_ms(held.lease_until_ms, now_ms)) {
        return Err(Refusal::LeaseLapsing);
    }
    Ok(())
}
