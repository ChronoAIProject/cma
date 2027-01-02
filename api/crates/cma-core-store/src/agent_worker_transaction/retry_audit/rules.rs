//! Decide when a retry needs the complete history audit again.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One hour in nanoseconds: the approved age of a complete audit, never an operator setting.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AUDIT_INTERVAL_NANOS: u128 = 3_600_000_000_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_AUDITS: usize = 10_000;

/// The Agent incarnation that one complete audit covered.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AuditedAgent<'a> {
    pub creation_key: &'a str,
    pub fingerprint: &'a str,
}

// Rule — An audit is fresh only while its age is below the approved interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_fresh_rule(age_nanos, result)))]
pub fn audit_fresh(age_nanos: u128) -> bool {
    age_nanos < AUDIT_INTERVAL_NANOS
}

// Rule — A recorded audit counts only for the same Agent incarnation and only while it is fresh.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_recent_rule(recorded, current, result)))]
pub fn audit_recent(recorded: Option<(AuditedAgent<'_>, u128)>, current: AuditedAgent<'_>) -> bool {
    match recorded {
        Some((audited, age_nanos)) => {
            audited.creation_key == current.creation_key
                && audited.fingerprint == current.fingerprint
                && audit_fresh(age_nanos)
        }
        None => false,
    }
}

// Rule — Another audit needs room as soon as the fixed number of audits is held.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audits_full_rule(held, result)))]
pub fn audits_full(held: usize) -> bool {
    held >= MAX_AUDITS
}

// Rule — Evict one audit with the greatest age, and none when no audit is held.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures oldest_audit_rule(ages_nanos, result)))]
pub fn oldest_audit(ages_nanos: &[u128]) -> Option<usize> {
    if ages_nanos.is_empty() {
        return None;
    }
    let mut oldest = 0;
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant oldest < index <= ages_nanos.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] ages_nanos@[i] <= ages_nanos@[oldest as int],
        decreases ages_nanos.len() - index
    ))]
    while index < ages_nanos.len() {
        if ages_nanos[index] > ages_nanos[oldest] {
            oldest = index;
        }
        index += 1;
    }
    Some(oldest)
}
