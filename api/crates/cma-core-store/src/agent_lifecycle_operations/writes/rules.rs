//! Decide how long a claimed operation waits, what counts as progress and when its claim is lost.
use cma_types::StoreError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The whole time that a parent has to become ready.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const READY_BUDGET_MS: i64 = 600_000;

// Rule — A write under a claim counts only when exactly its operation was found; otherwise the claim is lost.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_write_rule(matched, result)))]
pub fn claimed_write(matched: u64) -> Result<(), StoreError> {
    if matched == 1 {
        Ok(())
    } else {
        Err(StoreError::RevisionConflict {
            expected: 0,
            actual: 1,
        })
    }
}

// Rule — A retry waits five seconds, twice as long after each further attempt, and never more than a minute.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures lifecycle_retry_rule(attempts, delay)))]
pub fn retry_delay_ms(attempts: u32) -> i64 {
    match attempts {
        0 | 1 => 5_000,
        2 => 10_000,
        3 => 20_000,
        4 => 40_000,
        _ => 60_000,
    }
}

/// The next attempt after a refusal of the quota.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuotaRetry {
    pub delay_ms: i64,
    /// The refusals that are recorded with it.
    pub refusals: i64,
}

// Rule — The first refusal of the quota waits five seconds and the second one ten; a later one is final.
#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures lifecycle_quota_rule(refusals, retry)))]
pub fn quota_retry(refusals: Option<u32>) -> Option<QuotaRetry> {
    match refusals {
        None => Some(QuotaRetry {
            delay_ms: 5_000,
            refusals: 1,
        }),
        Some(1) => Some(QuotaRetry {
            delay_ms: 10_000,
            refusals: 2,
        }),
        Some(_) => None,
    }
}

// Rule — The time left ends at the deadline and is never more than the whole budget.
#[cfg_attr(verus_keep_ghost, verus_spec(left => ensures lifecycle_budget_rule(deadline, now, left)))]
pub fn ready_budget_ms(deadline: i64, now: i64) -> u64 {
    let left = deadline as i128 - now as i128;
    if left <= 0 {
        0
    } else if left >= READY_BUDGET_MS as i128 {
        READY_BUDGET_MS as u64
    } else {
        left as u64
    }
}

// Rule — One write records one or two adjacent observations.
#[cfg_attr(verus_keep_ghost, verus_spec(fit => ensures lifecycle_observations_rule(count, fit)))]
pub fn observations_fit(count: usize) -> bool {
    count == 1 || count == 2
}

/// The compared fields of one event.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EventFacts<'a> {
    pub phase: &'a str,
    pub status: &'a str,
    pub sequence: u64,
}

// Rule — A transition is recorded when an event of its phase has the same status or was already ready.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures lifecycle_progress_rule(known, phase, status, recorded)))]
pub fn progress_recorded(known: &[EventFacts<'_>], phase: &str, status: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= known@.len(),
            forall |i: int| 0 <= i < index ==> !records_progress(#[trigger] known@[i], phase, status),
        decreases known@.len() - index,
    ))]
    while index < known.len() {
        let event = known[index];
        if event.phase == phase && (event.status == status || event.status == "ready") {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — New events are numbered after the highest stored number, or after zero.
#[cfg_attr(verus_keep_ghost, verus_spec(highest => ensures lifecycle_highest_rule(known, highest)))]
pub fn highest_sequence(known: &[EventFacts<'_>]) -> u64 {
    let mut highest = 0;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= known@.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] known@[i]).sequence <= highest,
            highest == 0 || exists |i: int| 0 <= i < index && (#[trigger] known@[i]).sequence == highest,
        decreases known@.len() - index,
    ))]
    while index < known.len() {
        if known[index].sequence > highest {
            highest = known[index].sequence;
        }
        index += 1;
    }
    highest
}

// Rule — The next number follows directly, and there is none beyond the signed numbers that the store keeps.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures lifecycle_sequence_rule(sequence, next)))]
pub fn next_sequence(sequence: u64) -> Option<u64> {
    if sequence < i64::MAX as u64 {
        Some(sequence + 1)
    } else {
        None
    }
}
