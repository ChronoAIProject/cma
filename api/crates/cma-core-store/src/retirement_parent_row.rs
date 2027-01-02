//! Preserve the retirement parent decoder's field order and its original errors.

use cma_kit_mongo::integer::unsigned_value;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_parent_row_spec.rs");

/// The actual result of looking up the retained operation lease field.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementParentLease<T> {
    Missing,
    Null,
    Stored(T),
}

/// Decode the stored status, strict revision, and any non-null lease after the aggregate succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires retirement_parent_row_answers(aggregate, status, decode_status, revision, lease, decode_lease),
    ensures retirement_parent_row_result(aggregate, status, decode_status, missing_status, revision, lease, decode_lease, result),
))]
pub fn decode_retirement_parent_row<A, S, B, T, L, E>(
    aggregate: Result<A, E>,
    status: impl FnOnce() -> Option<B>,
    decode_status: impl FnOnce(B) -> Result<S, E>,
    missing_status: E,
    revision: impl FnOnce() -> Result<i64, E>,
    lease: impl FnOnce() -> RetirementParentLease<T>,
    decode_lease: impl FnOnce(T) -> Result<L, E>,
) -> Result<(A, S, i64, Option<L>), E> {
    let aggregate = aggregate?;
    let Some(status) = status() else {
        return Err(missing_status);
    };
    let status = decode_status(status)?;
    let revision = revision()?;
    let lease = match lease() {
        RetirementParentLease::Missing | RetirementParentLease::Null => None,
        RetirementParentLease::Stored(value) => Some(decode_lease(value)?),
    };
    Ok((aggregate, status, revision, lease))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetirementTimeRefusal {
    BeforeEpoch,
    Overflow,
}

/// Preserve the original clock arithmetic and the exact first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires retirement_clock_answers(now_ms, &elapsed, from_epoch, add_elapsed),
    ensures retirement_clock_result(now_ms, &elapsed, from_epoch, add_elapsed, &out),
))]
pub fn retirement_clock<T, D>(
    now_ms: i64,
    elapsed: D,
    from_epoch: impl FnOnce(u64) -> Option<T>,
    add_elapsed: impl FnOnce(T, D) -> Option<T>,
) -> Result<T, RetirementTimeRefusal> {
    let Some(millis) = unsigned_value(now_ms) else {
        return Err(RetirementTimeRefusal::BeforeEpoch);
    };
    let Some(start) = from_epoch(millis) else {
        return Err(RetirementTimeRefusal::Overflow);
    };
    match add_elapsed(start, elapsed) {
        Some(instant) => Ok(instant),
        None => Err(RetirementTimeRefusal::Overflow),
    }
}
