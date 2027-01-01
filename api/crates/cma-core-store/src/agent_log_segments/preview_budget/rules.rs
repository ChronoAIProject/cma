#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Charge the encoded catalog row, retain the capped sum, and refuse only above the limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preview_catalog_charge_rule(used, limit, bytes, result),
))]
pub fn catalog_charge(used: usize, limit: usize, bytes: usize) -> (usize, bool) {
    let used = used.saturating_add(bytes);
    (used, used <= limit)
}

// Rule — Count one read and its source bytes, preserving the result of the residual allowance check.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preview_source_charge_rule(reads, charged, remaining, bytes, result),
))]
pub fn source_charge(
    reads: usize,
    charged: usize,
    remaining: usize,
    bytes: usize,
) -> (Option<usize>, usize, Option<usize>) {
    (
        reads.checked_add(1),
        charged.saturating_add(bytes),
        remaining.checked_sub(bytes),
    )
}

// Rule — Admit nonnegative payload sizes that fit after reserving the response envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == preview_payload_size_rule(remaining, bytes),
))]
pub fn permits_payload(remaining: usize, bytes: i64) -> bool {
    bytes >= 0
        && bytes as u64 <= crate::agent_log_reader_rules::preview_payload_capacity(remaining) as u64
}

// Rule — After a successful query without a row, exhaust the scan. A row or malformed cursor consumes one allowance.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires remaining > 0,
    ensures result == preview_row_step_rule(remaining, found),
))]
pub fn remaining_rows(remaining: usize, found: bool) -> usize {
    if found {
        remaining - 1
    } else {
        0
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum QueryKind {
    CurrentOrder,
    CallerOffset(u64),
    PreviousSequence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QueryPlan {
    pub offset: u64,
    pub sort_override: Option<(&'static str, i32)>,
    pub hint_name: Option<&'static str>,
}

// Rule — Keep the requested offset or select descending sequence and its exact index at offset zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preview_query_plan_rule(kind, &result),
))]
pub fn query_plan(kind: &QueryKind) -> QueryPlan {
    match kind {
        QueryKind::CurrentOrder => QueryPlan {
            offset: 0,
            sort_override: None,
            hint_name: None,
        },
        QueryKind::CallerOffset(offset) => QueryPlan {
            offset: *offset,
            sort_override: None,
            hint_name: None,
        },
        QueryKind::PreviousSequence => QueryPlan {
            offset: 0,
            sort_override: Some(("seq", -1)),
            hint_name: Some("agent_log_sequence"),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ScanPlan {
    Complete,
    First {
        sort: (&'static str, i32),
    },
    StrictlyAfter {
        field: &'static str,
        operator: &'static str,
        cursor: i64,
        sort: (&'static str, i32),
    },
}

// Rule — Select no read at zero allowance, otherwise read from the original start or after the original cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preview_scan_plan_rule(remaining, after, result),
))]
pub fn scan_plan(remaining: usize, after: Option<i64>) -> ScanPlan {
    if remaining == 0 {
        ScanPlan::Complete
    } else if let Some(after) = after {
        ScanPlan::StrictlyAfter {
            field: "seq",
            operator: "$gt",
            cursor: after,
            sort: ("seq", 1),
        }
    } else {
        ScanPlan::First { sort: ("seq", 1) }
    }
}

// Rule — Charge a successful result for the original raw envelope, or the empty five-byte BSON document.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preview_raw_read_plan_rule(raw_bytes, result),
))]
pub fn raw_read_charge(raw_bytes: Option<usize>) -> usize {
    raw_bytes.unwrap_or(5)
}
