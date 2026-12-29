//! Classify an admitted legacy mutation after cleanup admission closes.
use super::{cleanup_allows_legacy, is_new_operation, retains_queued_inputs, NewOperation};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_mutation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupIntent {
    SendMessage,
    Control,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CleanupOperation {
    pub intent: CleanupIntent,
    pub sequence: u64,
    pub turn: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CleanupMutation<'a> {
    pub previous_operation: Option<u64>,
    pub next_operation: Option<CleanupOperation>,
    pub active_turn: Option<u64>,
    pub previous_queue: &'a [u64],
    pub next_queue: &'a [u64],
    pub had_first_message: bool,
    pub has_first_message: bool,
    pub logs_turn_start: bool,
    pub logs_owner_message: bool,
}

// Rule — Only changes to an operation's sequence can introduce new SendMessage or control work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_operation_rule(previous, next, result)))]
pub fn new_cleanup_operation(
    previous: Option<u64>,
    next: Option<CleanupOperation>,
) -> Option<NewOperation> {
    match next {
        Some(next) if is_new_operation(previous, next.sequence) => Some(NewOperation {
            sends_message: matches!(next.intent, CleanupIntent::SendMessage),
            turn_sequence: next.turn,
        }),
        _ => None,
    }
}

// Rule — A closed mutation may settle admitted work but cannot queue unseen input, start a turn or add message work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_mutation_rule(facts, result)))]
pub fn cleanup_mutation_allowed(facts: CleanupMutation<'_>) -> bool {
    cleanup_allows_legacy(
        new_cleanup_operation(facts.previous_operation, facts.next_operation),
        facts.active_turn,
        retains_queued_inputs(facts.previous_queue, facts.next_queue),
        !facts.had_first_message && facts.has_first_message,
        facts.logs_turn_start,
        facts.logs_owner_message,
    )
}
