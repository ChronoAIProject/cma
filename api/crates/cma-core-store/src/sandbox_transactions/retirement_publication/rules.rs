//! Decide when the pool cleanup of a retirement is closed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What was just learned about the pool claims of a retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PoolClaimObserved<R> {
    /// The next stored claim, or the end of the claims.
    Next(Option<R>),
    /// Whether the claim that was checked is settled.
    Settled(bool),
}

/// What follows for the pool cleanup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PoolClaimStep<R> {
    ReadNext,
    Check(R),
    Pending,
    Closed,
}

/// Rule — Every stored claim is checked before the next one is read. The first claim that is not settled keeps the cleanup pending, and only the end of the claims closes it.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures pool_claim_step_rule(observed, step)))]
pub fn pool_claim_step<R>(observed: PoolClaimObserved<R>) -> PoolClaimStep<R> {
    match observed {
        PoolClaimObserved::Next(Some(row)) => PoolClaimStep::Check(row),
        PoolClaimObserved::Next(None) => PoolClaimStep::Closed,
        PoolClaimObserved::Settled(true) => PoolClaimStep::ReadNext,
        PoolClaimObserved::Settled(false) => PoolClaimStep::Pending,
    }
}
