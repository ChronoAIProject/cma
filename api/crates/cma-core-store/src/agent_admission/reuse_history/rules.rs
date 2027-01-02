//! Decide what the complete log of a reused Agent says and how a reuse is recorded in it.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — The owner has written to an Agent when any entry of its complete log is an owner message.
#[cfg_attr(verus_keep_ghost, verus_spec(wrote => ensures reuse_owner_input_rule(owner_messages@, wrote)))]
pub fn owner_wrote(owner_messages: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= owner_messages@.len(),
            forall |seen: int| 0 <= seen < index ==> !#[trigger] owner_messages@[seen],
        decreases owner_messages@.len() - index
    ))]
    while index < owner_messages.len() {
        if owner_messages[index] {
            return true;
        }
        index += 1;
    }
    false
}

/// How a log without segments records a reuse.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyReuse {
    /// Store the proof of the unchanged log and leave the Agent as it is.
    Prove,
    /// Append the new entries and replace the Agent with them.
    Append,
}

// Rule — A reuse without a new entry only stores the proof of the log that it has read.
#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures reuse_legacy_write_rule(entries, write)))]
pub fn legacy_reuse(entries: usize) -> LegacyReuse {
    if entries == 0 {
        LegacyReuse::Prove
    } else {
        LegacyReuse::Append
    }
}
