use crate::report_snapshot::SnapshotKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_retirement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_retired_state_rule(kind, result)
))]
pub fn report_retired_state(kind: SnapshotKind) -> &'static str {
    if matches!(kind, SnapshotKind::Retained) {
        "view_retired"
    } else {
        "retired"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildFamily {
    Rows,
    Charts,
    Derived,
    Contributors,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_sweep_order_rule(projected, result)
))]
pub fn report_sweep_order(projected: bool) -> [Option<ChildFamily>; 4] {
    use ChildFamily::*;
    [
        Some(Rows),
        Some(Charts),
        if projected { Some(Derived) } else { None },
        if projected { Some(Contributors) } else { None },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SweepBatch {
    pub count: usize,
    pub remaining: u8,
    pub exhausted: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_sweep_batch_rule(fetched, available, result)
))]
pub fn report_sweep_batch(fetched: usize, available: u8) -> SweepBatch {
    let count = fetched.min(available as usize);
    SweepBatch {
        count,
        remaining: available - count as u8,
        exhausted: fetched <= available as usize,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_sweep_receipt_rule(write_errors, concern_error, count, expected, result)
))]
pub fn report_sweep_receipt(
    write_errors: bool,
    concern_error: bool,
    count: Option<i64>,
    expected: i64,
) -> bool {
    !write_errors && !concern_error && count == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_retirement_fenced_rule(matched, result)
))]
pub fn report_retirement_fenced(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures report_sweep_limit_rule(remaining, result)))]
pub fn report_sweep_limit(remaining: u8) -> i64 {
    i64::from(remaining) + 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures report_cleanup_deadline_rule(at, result)))]
pub fn report_cleanup_deadline(at: u64) -> Option<u64> {
    at.checked_add(60)
}
