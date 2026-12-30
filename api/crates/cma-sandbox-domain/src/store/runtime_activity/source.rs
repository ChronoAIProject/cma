use super::window::valid_capture_interval;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum RuntimeActivityCoverage {
    Unqualified,
    /// The trusted source policy must qualify all activity writers, membership
    /// fences, retention/reset rules and pre-effect desktop admission tracking.
    MonotonicWritersV1,
    /// Test-only memory fixtures cannot qualify a Mongo production observation.
    MemoryFixtureV1,
}

/// A qualified observation comes from one process outside replica mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_source_rule(processes, replica, uncertainty, coverage, result)))]
pub fn activity_source_qualified(
    processes: u32,
    replica: bool,
    uncertainty: u32,
    coverage: &RuntimeActivityCoverage,
) -> bool {
    processes == 1
        && !replica
        && uncertainty <= 1_000
        && !matches!(coverage, RuntimeActivityCoverage::Unqualified)
}

/// A qualified process must supply all eight source identities.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_context_rule(processes, replica, uncertainty, coverage, names, result)))]
pub fn valid_activity_source_context(
    processes: u32,
    replica: bool,
    uncertainty: u32,
    coverage: &RuntimeActivityCoverage,
    names: &[&str; 8],
) -> bool {
    if !activity_source_qualified(processes, replica, uncertainty, coverage) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall|i: int| 0 <= i < index ==> activity_source_name_rule(#[trigger] names@[i], true),
        decreases names.len() - index,
    ))]
    while index < names.len() {
        if !valid_activity_source_name(names[index]) {
            return false;
        }
        index += 1;
    }
    true
}

/// Source identifiers must contain a non-whitespace scalar and no control characters.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use the UTF-8 byte length in the proof"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_source_name_rule(value, result)))]
pub fn valid_activity_source_name(value: &str) -> bool {
    value.as_bytes().len() <= 512
        && value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !scalar.is_whitespace()))]
            |scalar: char| !scalar.is_whitespace(),
        )
        && value.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == activity_printable(scalar)))]
            |scalar: char| {
                // Unicode Cc has the stable ranges used by Rust core::char::is_control.
                let code = scalar as u32;
                code >= 32 && (code < 127 || code > 159)
            },
        )
}

/// The storage and tracking incarnations are opaque, nonempty UTF-8 strings.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use the UTF-8 byte length in the proof"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_identity_rule(value, result)))]
pub fn valid_activity_identity(value: &str) -> bool {
    !value.is_empty() && value.as_bytes().len() <= 512
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_header_rule(start, end, seconds, storage, producer, desktop, tracking, result)))]
pub fn valid_activity_header(
    start: i64,
    end: i64,
    seconds: u32,
    storage: &str,
    producer: &str,
    desktop: &str,
    tracking: &str,
) -> bool {
    valid_capture_interval(start, end)
        && seconds != 0
        && valid_activity_identity(storage)
        && producer == desktop
        && valid_activity_identity(tracking)
}

/// An equal watermark is sufficient. The increment orders observations within a second.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_watermark_rule(first_seconds, first_increment, last_seconds, last_increment, result)))]
pub fn activity_watermark_preserved(
    first_seconds: u32,
    first_increment: u32,
    last_seconds: u32,
    last_increment: u32,
) -> bool {
    last_seconds > first_seconds
        || (last_seconds == first_seconds && last_increment >= first_increment)
}
