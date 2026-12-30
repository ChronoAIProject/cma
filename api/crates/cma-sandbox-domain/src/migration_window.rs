//! Admission freshness using the exact operator authority window.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("migration_window_spec.rs");

/// Admit only a captured instant inside a window at most 30 seconds wide.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures migration_window_rule(issued, expires, now, result)))]
pub fn migration_window_is_current(issued: i64, expires: i64, now: i64) -> bool {
    issued <= now && now <= expires && i128::from(expires) - i128::from(issued) <= 30_000
}
