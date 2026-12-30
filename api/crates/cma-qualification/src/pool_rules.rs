//! Matching and reporting for the bounded warm pool checkpoints.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("pool_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_ALIASES: usize = 16;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AliasSource {
    Member,
    Operation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == contains_rule(known@, candidate)))]
pub fn contains_alias(known: &[String], candidate: &str) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= known.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] known@[j]@ != candidate@,
        decreases known.len() - i
    ))]
    while i < known.len() {
        if known[i].as_str() == candidate {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == offered_rule(armed, known@, selectors@)))]
pub fn offered(armed: &str, known: &[String], selectors: &[&str]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= selectors.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] selectors@[j]@ != armed@
                && !contains_rule(known@, selectors@[j]),
        decreases selectors.len() - i
    ))]
    while i < selectors.len() {
        if selectors[i] == armed || contains_alias(known, selectors[i]) {
            return true;
        }
        i += 1;
    }
    false
}

/// An operation may offer an empty alias. The explicit member relay rejects it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == alias_rule(source, armed, known@, candidate)))]
pub fn add_alias(source: AliasSource, armed: &str, known: &[String], candidate: &str) -> bool {
    if matches!(source, AliasSource::Member) && candidate.is_empty() {
        return false;
    }
    candidate != armed && !contains_alias(known, candidate) && known.len() < MAX_ALIASES
}

/// Why a held operation resumed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WarmPoolResumeCause {
    /// The arm released it.
    Released,
    /// Its hold ended before any release.
    HoldExpired,
    /// The arm was dropped without a release.
    ArmDropped,
}

impl WarmPoolResumeCause {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result@ == cause_rule(self)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Released => "released",
            Self::HoldExpired => "hold_expired",
            Self::ArmDropped => "arm_dropped",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == release_rule(remaining_ns)))]
pub fn release_cause(remaining_ns: u128) -> WarmPoolResumeCause {
    if remaining_ns == 0 {
        WarmPoolResumeCause::HoldExpired
    } else {
        WarmPoolResumeCause::Released
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == release_time_rule(arrived_ms, hold_ms)))]
pub fn release_time(arrived_ms: u64, hold_ms: u64) -> u64 {
    arrived_ms.saturating_add(hold_ms)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == held_time_rule(arrived_ms, resumed_ms)))]
pub fn held_time(arrived_ms: u64, resumed_ms: u64) -> u64 {
    resumed_ms.saturating_sub(arrived_ms)
}
