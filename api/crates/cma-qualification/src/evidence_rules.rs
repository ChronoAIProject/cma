//! Deterministic receipt decisions after parsing and authority projection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("evidence_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RECEIPT_BYTES: usize = 8_192;

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures safe_positive_rule(value, accepted)))]
pub(crate) fn safe_positive(value: u64) -> bool {
    value > 0 && value <= MAX_SAFE_INTEGER
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures receipt_size_rule(bytes, accepted)))]
pub(crate) fn receipt_size_allowed(bytes: usize) -> bool {
    bytes <= MAX_RECEIPT_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_spec(bounds =>
    requires utc as int + uncertainty as int <= u128::MAX,
    ensures clock_bounds_rule(utc, uncertainty, bounds)
))]
pub(crate) fn clock_bounds(utc: u128, uncertainty: u128) -> (u128, u128) {
    (utc.saturating_sub(uncertainty), utc + uncertainty)
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) struct ReceiptChecks {
    pub valid: bool,
    pub candidate: bool,
    pub scope: bool,
    pub source_and_clock: bool,
    pub kind: bool,
    pub authority: bool,
    pub artifact: bool,
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum ReceiptDecision {
    Malformed,
    Candidate,
    Scope,
    Source,
    Kind,
    Authority,
    Artifact,
    Accepted,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures receipt_acceptance_rule(checks, decision)))]
pub(crate) fn receipt_decision(checks: ReceiptChecks) -> ReceiptDecision {
    if !checks.valid {
        ReceiptDecision::Malformed
    } else if !checks.candidate {
        ReceiptDecision::Candidate
    } else if !checks.scope {
        ReceiptDecision::Scope
    } else if !checks.source_and_clock {
        ReceiptDecision::Source
    } else if !checks.kind {
        ReceiptDecision::Kind
    } else if !checks.authority {
        ReceiptDecision::Authority
    } else if !checks.artifact {
        ReceiptDecision::Artifact
    } else {
        ReceiptDecision::Accepted
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum WindowDecision {
    Outside,
    Ambiguous,
    Contained,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision =>
    ensures window_rule(earliest, latest, opened, now, decision)
))]
pub(crate) fn window_decision(
    earliest: u128,
    latest: u128,
    opened: u128,
    now: u128,
) -> WindowDecision {
    if latest < opened || earliest > now {
        WindowDecision::Outside
    } else if earliest < opened || latest > now {
        WindowDecision::Ambiguous
    } else {
        WindowDecision::Contained
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) enum ClockOrder {
    Before,
    Equal,
    After,
    Ambiguous,
}

#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures clock_order_rule(first, second, monotonic, order)))]
pub(crate) fn clock_order(
    first: (u128, u128),
    second: (u128, u128),
    monotonic: Option<(u128, u128)>,
) -> ClockOrder {
    if let Some((left, right)) = monotonic {
        if left < right {
            return ClockOrder::Before;
        }
        if left == right {
            return ClockOrder::Equal;
        }
        return ClockOrder::After;
    }
    if first.1 < second.0 {
        ClockOrder::Before
    } else if first.1 == second.0 {
        ClockOrder::Equal
    } else if first.0 > second.1 {
        ClockOrder::After
    } else {
        ClockOrder::Ambiguous
    }
}

/// A committed renewal must extend beyond the last possible observation time.
#[cfg_attr(verus_keep_ghost, verus_spec(decision =>
    ensures renewal_time_rule(earliest, latest, lease_end, decision)
))]
pub(crate) fn renewal_time_decision(
    earliest: u128,
    latest: u128,
    lease_end: u128,
) -> WindowDecision {
    if lease_end <= earliest {
        WindowDecision::Outside
    } else if lease_end <= latest {
        WindowDecision::Ambiguous
    } else {
        WindowDecision::Contained
    }
}

/// A complete fault must have an ordered begin, observation and end in the observation window.
#[cfg_attr(verus_keep_ghost, verus_spec(decision =>
    ensures fault_time_rule(begin, end, begin_to_observation, observation_to_end, opened, now, decision)
))]
pub(crate) fn fault_time_decision(
    begin: (u128, u128),
    end: (u128, u128),
    begin_to_observation: ClockOrder,
    observation_to_end: ClockOrder,
    opened: u128,
    now: u128,
) -> WindowDecision {
    if matches!(begin_to_observation, ClockOrder::After)
        || matches!(observation_to_end, ClockOrder::After)
        || begin.1 < opened
        || end.0 > now
    {
        WindowDecision::Outside
    } else if matches!(begin_to_observation, ClockOrder::Ambiguous)
        || matches!(observation_to_end, ClockOrder::Ambiguous)
        || begin.0 < opened
        || end.1 > now
    {
        WindowDecision::Ambiguous
    } else {
        WindowDecision::Contained
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures ascii_alphanumeric_rule(byte, allowed)))]
pub(crate) fn ascii_alphanumeric(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z')
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures opaque_id_rule(bytes@, allowed)))]
pub(crate) fn opaque_id_allowed(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= 128
        && ascii_alphanumeric(bytes[0])
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == id_suffix_byte(*byte)))]
            |byte: &u8| ascii_alphanumeric(*byte) || matches!(*byte, b'_' | b'.' | b':' | b'-'),
        )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const TIMESTAMP_LIMIT: u128 = 1_000_000_000_000_000_000_000_000_000_000;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures timestamp_limit_rule(value, allowed)))]
pub(crate) fn timestamp_ns_allowed(value: u128) -> bool {
    value < TIMESTAMP_LIMIT
}
