//! Decide how a control writes the log of its interrupted turn.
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
