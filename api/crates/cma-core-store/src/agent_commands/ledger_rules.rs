//! Decisions for command rows on the caller's transaction.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_rules_spec.rs");

// Rule — An interruption matches the stored revision and writes its successor. A revision that BSON cannot store has neither.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interruption_revisions_rule(current, result)))]
pub fn interruption_revisions(current: u64) -> Option<(i64, u64)> {
    if current > i64::MAX as u64 {
        return None;
    }
    Some((current as i64, current + 1))
}

// Rule — One dispatch operation has at most one command. A second row refuses the result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sole_operation_row_rule(first, second, result)))]
pub fn sole_operation_row<T>(first: Option<T>, second: Option<T>) -> Result<Option<T>, ()> {
    if second.is_some() {
        return Err(());
    }
    Ok(first)
}

// Rule — List only input that its owner may still edit and cancel, and refuse a list above the queue capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_input_row_rule(cancellable, editable, listed, capacity, result)))]
pub fn queued_input_row(
    cancellable: bool,
    editable: bool,
    listed: usize,
    capacity: usize,
) -> Result<bool, ()> {
    let selected = cancellable && editable;
    if listed > capacity || (selected && listed == capacity) {
        return Err(());
    }
    Ok(selected)
}
