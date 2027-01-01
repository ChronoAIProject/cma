#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_window_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WindowDecision {
    Corrupt,
    OtherOwner,
    Select,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexedWindow<'a> {
    pub schema: Option<i64>,
    pub revision: u64,
    pub sandbox: &'a String,
    pub owner: &'a String,
    pub start: u64,
    pub end: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptPoint<'a> {
    pub schema: i64,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub at: u64,
}

/// Validate every matching initial row before considering its owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures window_decision_rule(window, point, already_selected, result)
))]
pub fn window_decision(
    window: &IndexedWindow<'_>,
    point: &ReceiptPoint<'_>,
    already_selected: bool,
) -> WindowDecision {
    if !matches!(window.schema, Some(schema) if schema == point.schema)
        || window.revision != 1
        || window.sandbox.as_str() != point.sandbox
        || window.start > point.at
        || point.at >= window.end
    {
        return WindowDecision::Corrupt;
    }
    if window.owner.as_str() != point.owner {
        WindowDecision::OtherOwner
    } else if already_selected {
        WindowDecision::Corrupt
    } else {
        WindowDecision::Select
    }
}

#[cfg(test)]
#[path = "receipt_window_tests.rs"]
mod tests;
