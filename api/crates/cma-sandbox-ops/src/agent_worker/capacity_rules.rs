#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CapacityIdentity<'a> {
    pub agent: &'a str,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub active_turn: Option<u64>,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Resume only the recorded conversation of the same Agent creation and the same admitted turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_identity_rule(current, retained, result)))]
pub fn matches_capacity_identity(
    current: CapacityIdentity<'_>,
    retained: CapacityIdentity<'_>,
) -> bool {
    current.agent == retained.agent
        && current.creation_key == retained.creation_key
        && current.creation_fingerprint == retained.creation_fingerprint
        && current.conversation == retained.conversation
        && current.generation == retained.generation
        && current.active_turn == retained.active_turn
}

// Rule — CLAUDE.md §5, The database is the only authority. The writer fence is the one immediately preceding the current Agent's next fence, and the Agent cannot precede the recovery record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_fence_rule(writer, next_agent, next_work, result)))]
pub fn matches_capacity_fence(writer: u64, next_agent: u64, next_work: u64) -> bool {
    next_agent >= next_work && writer.checked_add(1) == Some(next_agent)
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. The request carries the recorded boot and provider generation together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_boot_rule(boot, generation, result)))]
pub fn capacity_boot(boot: Option<&str>, generation: Option<u64>) -> Option<(&str, u64)> {
    Some((boot?, generation?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryCompletion {
    Retained,
    Finish { revision: u64 },
    Overflow,
}

// Rule — CLAUDE.md §5, The database is the only authority. Completing an attaching record requires exactly its next revision. A retained record is compared unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_completion_rule(attaching, revision, result)))]
pub fn recovery_completion(attaching: bool, revision: u64) -> RecoveryCompletion {
    if !attaching {
        return RecoveryCompletion::Retained;
    }
    match revision.checked_add(1) {
        Some(revision) => RecoveryCompletion::Finish { revision },
        None => RecoveryCompletion::Overflow,
    }
}
