//! Admission and retained-size checks for the legacy inactivity scan.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LEGACY_ROWS: i64 = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LEGACY_BYTES: i64 = 4 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Probe<'a, T> {
    ExpectedRows,
    Empty,
    Read {
        ids: &'a [T],
        limit: i64,
        hint: &'static str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Totals {
    Invalid,
    Rows,
    Bytes,
    Fits,
}

/// Rule — Only live Agents without captured evidence need a legacy probe.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures legacy_log_source_rule(live, captured, needed)))]
pub fn legacy_log_source(live: bool, captured: bool) -> bool {
    live && !captured
}

/// Rule — Refuse at the Agent cap. Sum the admitted heads with u64 saturation.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures record_legacy_head_rule(agents, cap, rows, head, next)))]
pub fn record_legacy_head(agents: usize, cap: usize, rows: u64, head: u64) -> Option<u64> {
    if agents == cap {
        None
    } else {
        Some(rows.saturating_add(head))
    }
}

/// Rule — Refuse an oversized head before probing. For a nonempty inventory, read up to one row beyond the cap on the Agent sequence index.
#[cfg_attr(verus_keep_ghost, verus_spec(probe => ensures legacy_log_probe_rule(ids, expected_rows, probe)))]
pub fn legacy_log_probe<'a, T>(ids: &'a [T], expected_rows: u64) -> Probe<'a, T> {
    if expected_rows > MAX_LEGACY_ROWS as u64 {
        Probe::ExpectedRows
    } else if ids.is_empty() {
        Probe::Empty
    } else {
        Probe::Read {
            ids,
            limit: MAX_LEGACY_ROWS + 1,
            hint: "agent_log_sequence",
        }
    }
}

/// Rule — Require both positive Int64 totals, then check the row cap before the byte cap.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict => ensures legacy_log_totals_rule(rows, bytes, verdict)))]
pub fn legacy_log_totals(rows: Option<i64>, bytes: Option<i64>) -> Totals {
    match (rows, bytes) {
        (Some(rows), Some(bytes)) if rows > 0 && bytes > 0 => {
            if rows > MAX_LEGACY_ROWS {
                Totals::Rows
            } else if bytes > MAX_LEGACY_BYTES {
                Totals::Bytes
            } else {
                Totals::Fits
            }
        }
        _ => Totals::Invalid,
    }
}
