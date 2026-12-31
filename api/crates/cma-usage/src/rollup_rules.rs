//! Source and coverage requirements for retained allocation rollups.
use crate::allocation_bucket_coverage::same_allocation;
use crate::sandbox_metrics::allocation::{Continuity, PROJECTION_VERSION};
use crate::sandbox_metrics::{MetricsError, Range, Result};
use crate::sandbox_usage::SandboxUsage;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rollup_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const DAY_SECONDS: u64 = 86_400;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const RETAINED_SECONDS: u64 = 31 * DAY_SECONDS;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RollupSource<'a> {
    pub version: u32,
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub day: u64,
    pub watermark: u64,
    pub interval: Range,
    pub continuity: Option<Continuity>,
    pub tail: u64,
    pub start_closed: bool,
    pub complete: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures rollup_source_rule(state, requested, day, rollup, allowed),
))]
pub fn valid_rollup_source(
    state: &SandboxUsage,
    requested: Range,
    day: u64,
    rollup: &RollupSource<'_>,
) -> bool {
    if rollup.version != PROJECTION_VERSION as u32
        || rollup.continuity.is_none()
        || rollup.day != day
        || rollup.interval.from != requested.from
        || rollup.interval.to != requested.to
        || state.sandbox_id.0.as_str() != rollup.sandbox_id
        || state.owner.0.as_str() != rollup.owner
    {
        return false;
    }
    if state.revision == rollup.watermark {
        return rollup.tail == 0 || same_allocation(&state.current_allocation(), &state.allocation);
    }
    state.revision > rollup.watermark
        && (rollup.start_closed || state.created_at >= requested.from)
        && rollup.complete
        && rollup.tail == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(day => ensures utc_rollup_day(timestamp, day)))]
pub fn rollup_day(timestamp: u64) -> u64 {
    timestamp / DAY_SECONDS * DAY_SECONDS
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures rollup_read_range_rule(count, requested, result),
))]
pub fn checked_rollup_day(count: usize, requested: Range) -> Result<u64> {
    if count > 200 || requested.seconds() > DAY_SECONDS {
        return Err(MetricsError::Busy);
    }
    Ok(rollup_day(requested.from))
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures requested_rollup_slice_rule(slices@, actual, selected),
))]
pub fn requested_rollup_slice(slices: &[Range], actual: Range) -> Option<Range> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slices.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] slices@[i] != actual,
        decreases slices.len() - index,
    ))]
    while index < slices.len() {
        let slice = slices[index];
        if slice.from == actual.from && slice.to == actual.to {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let i = index as int;
                assert(slices@[i] == actual);
            }
            return Some(slice);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures first_rollup_source_rule(states@, requested, day, rollup, selected),
))]
pub fn first_rollup_source(
    states: &[SandboxUsage],
    requested: Range,
    day: u64,
    rollup: &RollupSource<'_>,
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= states.len(),
            forall |i: int| 0 <= i < index ==> !#[trigger] rollup_source_rule(&states@[i], requested, day, rollup, true),
        decreases states.len() - index,
    ))]
    while index < states.len() {
        let state = &states[index];
        if valid_rollup_source(state, requested, day, rollup) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let i = index as int;
                assert(0 <= i < states@.len());
                assert(rollup_source_rule(&states@[i], requested, day, rollup, true));
            }
            return Some(index);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!rollup_source_rule(&states@[index as int], requested, day, rollup, true));
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(field =>
    ensures rollup_evidence_field_rule(version, field),
))]
pub fn rollup_evidence_field(version: u32) -> Option<&'static str> {
    if version == PROJECTION_VERSION as u32 {
        Some("revision_evidence")
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RollupPublication {
    pub day: u64,
    pub start_closed: bool,
    pub expires: Option<u64>,
    pub match_revision: i64,
    pub legacy_versions: [i32; 2],
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures rollup_publication_rule(from, observed, revision, plan),
))]
pub fn rollup_publication(from: u64, observed: u64, revision: u64) -> RollupPublication {
    let day = rollup_day(from);
    RollupPublication {
        day,
        expires: day.checked_add(RETAINED_SECONDS),
        start_closed: observed > from,
        match_revision: if revision <= i64::MAX as u64 {
            revision as i64
        } else {
            (revision as i128 - 18_446_744_073_709_551_616_i128) as i64
        },
        legacy_versions: [1, 2],
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(closed =>
    ensures rollup_start_closed_rule(stored, closed),
))]
pub fn decoded_rollup_start_closed(stored: Option<bool>) -> bool {
    stored.unwrap_or(false)
}
