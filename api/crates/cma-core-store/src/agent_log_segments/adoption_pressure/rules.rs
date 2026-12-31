#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Start staging when the pending append reaches the entry trigger.
#[cfg_attr(verus_keep_ghost, verus_spec(stage => ensures adoption_entry_trigger(retained, pending, trigger, stage)))]
pub fn reaches_entry_trigger(retained: u64, pending: u64, trigger: u64) -> bool {
    retained.saturating_add(pending) >= trigger
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeasuredHistory {
    pub revision: u64,
    pub head: u64,
    pub entries: u64,
}

/// A stored size counts only for the exact Agent revision and its complete history.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures measured_history_rule(measured, revision, head, current)))]
pub fn measures_current_history(measured: MeasuredHistory, revision: u64, head: u64) -> bool {
    measured.revision == revision && measured.head == head && measured.entries == head
}

/// Add one encoded row. No total is left once it reaches the trigger.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_bytes_rule(total, added, trigger, result)))]
pub fn bytes_below_trigger(total: usize, added: usize, trigger: usize) -> Option<usize> {
    if total >= trigger || added >= trigger - total {
        return None;
    }
    Some(total + added)
}
