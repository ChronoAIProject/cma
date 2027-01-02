//! Decide how a control writes the log of its interrupted turn.
use crate::agent_worker_capacity::rules::CapacityLog;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What a control does with the proof of a log without segments.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyStep {
    /// Prove the history again and append the entries behind it.
    Append,
    /// Carry the stored proof to the next revision.
    Carry,
}

// Rule — A control appends behind its log exactly when it has an entry.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures legacy_step_rule(entries, step)))]
pub fn legacy_step(entries: usize) -> LegacyStep {
    if entries == 0 {
        LegacyStep::Carry
    } else {
        LegacyStep::Append
    }
}

// Rule — A history is proved only by a checkpoint that is there and valid.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures proved_history_rule(valid, proved)))]
pub fn proved_history(valid: Option<bool>) -> bool {
    matches!(valid, Some(true))
}

// Rule — A control interrupts a turn exactly when one of its entries does, at whatever place it stands.
#[cfg_attr(verus_keep_ghost, verus_spec(interrupts => ensures control_interruption_rule(entries, interrupts)))]
pub fn control_interrupts(entries: &[CapacityLog<'_>]) -> bool {
    let mut interrupts = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries.len(),
            interrupts == exists |i: int| 0 <= i < index && (#[trigger] entries@[i]) is TurnInterrupted,
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        interrupts = interrupts || matches!(entries[index], CapacityLog::TurnInterrupted);
        index += 1;
    }
    interrupts
}
