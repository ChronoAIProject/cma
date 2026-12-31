//! History window used during Home Backup retention publication.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retention_rules_spec.rs");

// The thirtieth preceding local day is included in full. UTC+08:00 is fixed.
#[cfg_attr(verus_keep_ghost, verus_spec(cutoff =>
    ensures home_backup_history_cutoff_rule(seconds, cutoff)
))]
pub fn home_backup_history_cutoff(seconds: u64) -> u64 {
    let earliest = if seconds >= 2_592_000 {
        seconds - 2_592_000
    } else {
        0
    };
    // Even at u64::MAX, the window subtraction leaves room for the offset.
    let shifted = earliest + 28_800;
    let midnight = shifted - shifted % 86_400;
    if midnight >= 28_800 {
        midnight - 28_800
    } else {
        0
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures home_backup_history_row_rule(previous_rows, allowed)
))]
pub fn home_backup_history_row_allowed(previous_rows: usize) -> bool {
    previous_rows < 4096
}

#[cfg_attr(verus_keep_ghost, verus_spec(limit =>
    ensures home_backup_history_query_limit_rule(limit)
))]
pub fn home_backup_history_query_limit() -> i64 {
    4097
}
