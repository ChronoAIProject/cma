use super::completeness_rules::MinuteOutcome;
use crate::completeness_contract::compare_utf8;
use std::cmp::Ordering::Equal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_rebuild_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebuildCoordinateError {
    NegativeMinute,
    InvalidScope,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    rebuild_minute_rule(valid_source, stored, result)
))]
pub fn rebuild_minute(valid_source: bool, stored: i64) -> Result<u64, RebuildCoordinateError> {
    if stored < 0 {
        return Err(RebuildCoordinateError::NegativeMinute);
    }
    let minute = stored as u64;
    if !valid_source || !minute.is_multiple_of(60) {
        return Err(RebuildCoordinateError::InvalidScope);
    }
    Ok(minute)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    rebuild_head_rule(exact, same_fact, queued_revision, current_revision, result)
))]
pub fn rebuild_head_allows(
    exact: bool,
    same_fact: bool,
    queued_revision: u64,
    current_revision: u64,
) -> bool {
    exact || (same_fact && current_revision > queued_revision)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RebuildScope<'a> {
    pub minute: u64,
    pub stream: &'a str,
    pub source: &'a str,
    pub epoch: &'a str,
    pub owner: &'a str,
    pub namespace: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    rebuild_manifest_rule(version, held, frozen, current, retained, resource_matches, result)
))]
pub fn rebuild_manifest_matches(
    version: u8,
    held: bool,
    frozen: bool,
    current: RebuildScope<'_>,
    retained: RebuildScope<'_>,
    resource_matches: bool,
) -> bool {
    version == 1
        && !held
        && frozen
        && current.minute == retained.minute
        && matches!(compare_utf8(current.stream, retained.stream), Equal)
        && matches!(compare_utf8(current.source, retained.source), Equal)
        && matches!(compare_utf8(current.epoch, retained.epoch), Equal)
        && matches!(compare_utf8(current.owner, retained.owner), Equal)
        && matches!(compare_utf8(current.namespace, retained.namespace), Equal)
        && resource_matches
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    rebuild_delay_rule(outcome, result)
))]
pub fn rebuild_delay(outcome: MinuteOutcome) -> Option<i64> {
    match outcome {
        MinuteOutcome::Retry(_) => Some(60_000),
        MinuteOutcome::Staged | MinuteOutcome::Held(_) => None,
    }
}
