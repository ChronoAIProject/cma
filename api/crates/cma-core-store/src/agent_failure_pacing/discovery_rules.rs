//! Decide which indexed arms and rows one bounded Agent work discovery reads.

use cma_sandbox_domain::placement::WorkScope;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_rules_spec.rs");

/// The index that serves the outer scan of one discovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkIndex {
    Due,
    Paced,
}

/// One row of the startup page beside the shard that its Sandbox identity gives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StartupRow<'a> {
    pub id: &'a [u8],
    /// The stored time as written. Its last byte names the zone.
    pub ready_at: &'a [u8],
    pub ready_ms: Option<i64>,
    pub stored_shard: Option<i64>,
    pub sandbox_shard: u16,
}

// Rule — A startup page has 1 to its maximum of rows and continues only a cursor of the same placement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_page_rule(limit, maximum, cursor_accepted, result)))]
pub fn startup_page_accepted(limit: u16, maximum: u16, cursor_accepted: Option<bool>) -> bool {
    1 <= limit && limit <= maximum && cursor_accepted != Some(false)
}

// Rule — A startup row is a candidate only with its own scanned shard and a UTC time at or after 1970.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_row_rule(scope, row, result)))]
pub fn startup_row_accepted(scope: &WorkScope<'_>, row: &StartupRow<'_>) -> bool {
    let ready = match row.ready_ms {
        Some(ready_ms) => ready_ms >= 0,
        None => false,
    };
    let time = row.ready_at;
    let utc = time.len() > 0 && time[time.len() - 1] == b'Z';
    let shard = row.sandbox_shard;
    row.id.len() > 0
        && utc
        && ready
        && row.stored_shard == Some(shard as i64)
        && scope.accepts_placement(scope.placement_revision, shard, shard)
}

// Rule — Read the due index when due work exists, otherwise the paced index, and nothing without both.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_index_rule(ordinary, paced, result)))]
pub fn discovery_index(ordinary: bool, paced: bool) -> Option<WorkIndex> {
    if ordinary {
        Some(WorkIndex::Due)
    } else if paced {
        Some(WorkIndex::Paced)
    } else {
        None
    }
}
