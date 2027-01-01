//! Successor for the durable and currently held warm pool fences.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_fence_spec.rs");

/// Rule — Advance past the durable and incumbent fences or refuse unsigned overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_lease_successor_rule(durable, incumbent, result),
))]
pub fn pool_lease_successor(durable: u64, incumbent: Option<u64>) -> Option<u64> {
    let floor = match incumbent {
        Some(fence) if fence > durable => fence,
        _ => durable,
    };
    floor.checked_add(1)
}

/// Additional predecessor predicate for the target's lease compare-and-swap.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolLeasePredecessor {
    Held(u64),
    Unfenced,
    Durable(u64),
}

/// Revision write for a successful lease change.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolLeaseRevision {
    Keep,
    Set(i64),
    Overflow,
}

/// The MongoDB filter and write use observations from the same target row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolLeaseCasPlan {
    pub predecessor: PoolLeasePredecessor,
    pub revision: PoolLeaseRevision,
}

/// Rule — Choose the exact held or durable predecessor and the optional signed revision write.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_lease_cas_rule(durable, incumbent, revision, bump, result),
))]
pub fn plan_pool_lease_cas(
    durable: u64,
    incumbent: Option<u64>,
    revision: u64,
    bump: bool,
) -> PoolLeaseCasPlan {
    let predecessor = match incumbent {
        Some(held) => PoolLeasePredecessor::Held(held),
        None if durable == 0 => PoolLeasePredecessor::Unfenced,
        None => PoolLeasePredecessor::Durable(durable),
    };
    let revision = if !bump {
        PoolLeaseRevision::Keep
    } else if revision < i64::MAX as u64 {
        PoolLeaseRevision::Set(revision as i64 + 1)
    } else {
        PoolLeaseRevision::Overflow
    };
    PoolLeaseCasPlan {
        predecessor,
        revision,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PoolLeaseFenceReadback {
    Current,
    Superseded,
    StaleFence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolLeaseWriteStep {
    Applied,
    ReadHeldFence(u64),
    Superseded,
    StaleFence,
}

/// Rule — Publish only an exact match and classify a miss using the actual held-fence readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures pool_lease_write_step_rule(matched, predecessor, readback, result),
))]
pub fn pool_lease_write_step(
    matched: u64,
    predecessor: PoolLeasePredecessor,
    readback: Option<PoolLeaseFenceReadback>,
) -> PoolLeaseWriteStep {
    if matched == 1 {
        return PoolLeaseWriteStep::Applied;
    }
    match (predecessor, readback) {
        (PoolLeasePredecessor::Held(fence), None) => PoolLeaseWriteStep::ReadHeldFence(fence),
        (PoolLeasePredecessor::Held(_), Some(PoolLeaseFenceReadback::StaleFence)) => {
            PoolLeaseWriteStep::StaleFence
        }
        _ => PoolLeaseWriteStep::Superseded,
    }
}
