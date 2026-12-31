#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only a turn that stops being active needs retained text publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closing_turn_rule(current, next, result)))]
pub fn closing_turn(current: Option<u64>, next: Option<u64>) -> Option<u64> {
    if current == next {
        None
    } else {
        current
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Terminal(u64),
    Message,
    Other,
}

// Rule — Select the earliest terminal event belonging to the closing turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_terminal_rule(events@, turn, result)))]
pub fn first_terminal(events: &[Event], turn: u64) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= events.len(), forall |i: int| 0 <= i < index ==> events@[i] != Event::Terminal(turn), decreases events.len() - index))]
    while index < events.len() {
        if matches!(events[index], Event::Terminal(observed) if observed == turn) {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — Use the last message strictly before the terminal event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures last_message_rule(prefix@, result)))]
pub fn last_message(prefix: &[Event]) -> Option<usize> {
    let mut index = prefix.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= prefix.len(), forall |i: int| index <= i < prefix.len() ==> prefix@[i] != Event::Message, decreases index))]
    while index > 0 {
        index -= 1;
        if matches!(prefix[index], Event::Message) {
            return Some(index);
        }
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageChange {
    Insert,
    Retain,
    Conflict,
}

// Rule — Reuse equal text, reject a different retained message and add only missing text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_message_rule(text, existing, result)))]
pub fn message_change(text: &str, existing: Option<&str>) -> MessageChange {
    match existing {
        None => MessageChange::Insert,
        Some(existing) if existing == text => MessageChange::Retain,
        Some(_) => MessageChange::Conflict,
    }
}

// Rule — The inserted log moves each following sequence by one, with no wraparound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_seq_rule(sequence, result)))]
pub fn next_sequence(sequence: u64) -> Option<u64> {
    sequence.checked_add(1)
}
