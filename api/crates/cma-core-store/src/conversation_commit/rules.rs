//! When a conversation write may go on, and how it reports what it did not store.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::agent_log_segments::conversation::checkpoint::rules::Authority;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A write goes on while its queue still waits for it. A write that no queue waits for has no such end.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures queue_open_rule(rest_ns, open)))]
pub fn queue_open(rest_ns: Option<i128>) -> bool {
    match rest_ns {
        Some(rest) => rest > 0,
        None => true,
    }
}

// Rule — A checkpoint says that it was not stored when the store was unavailable before its commit. Every other refusal and every other write keep their own answer.
#[cfg_attr(verus_keep_ghost, verus_spec(unpublished =>
    ensures names_unpublished_rule(checkpoint, unavailable, unpublished)
))]
pub fn names_unpublished(checkpoint: bool, unavailable: bool) -> bool {
    checkpoint && unavailable
}

// Rule — Only the live recorder may move its Agent to segments, and only with entries to write.
#[cfg_attr(verus_keep_ghost, verus_spec(adopts => ensures checkpoint_adopts_rule(authority, writes, adopts)))]
pub fn checkpoint_adopts<G, P>(authority: &Authority<G, P>, writes: bool) -> bool {
    matches!(authority, Authority::Live) && writes
}

// Rule — A publication has fenced its writer before it wrote. A replay and a quiet checkpoint are fenced after their step.
#[cfg_attr(verus_keep_ghost, verus_spec(after => ensures fenced_after_rule(published, after)))]
pub fn fenced_after(published: bool) -> bool {
    !published
}

// Rule — A stored answer is given without a proof only when its caller expects no Agent and no member owns Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(proof => ensures answer_needs_proof_rule(expected, owned, proof)))]
pub fn answer_needs_proof(expected: bool, owned: bool) -> bool {
    expected || owned
}

/// What is known of the turn that a write may start.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SetupTurn {
    /// The command of the write belongs to an onboarding.
    pub onboarding: bool,
    /// The first message of the Agent is its setup.
    pub setup: bool,
    /// The turn of the first message.
    pub first: Option<u64>,
    pub active: Option<u64>,
    /// The write starts the active turn.
    pub starts: bool,
}

// Rule — A write is named a setup only when its onboarding starts the very turn of the setup message.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures setup_turn_rule(turn, named)))]
pub fn starts_setup(turn: SetupTurn) -> bool {
    match (turn.first, turn.active) {
        (Some(first), Some(active)) => {
            turn.onboarding && turn.setup && turn.starts && first == active
        }
        _ => false,
    }
}

/// Where an attempt of a checkpoint failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FailedAt {
    Opening,
    Writing,
    Refused,
    Commit,
}

/// How a checkpoint counts a failed attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountedRetry {
    Unavailable,
    Conflict,
}

// Rule — A checkpoint counts only an attempt after which its caller or the next attempt goes on. Before the first write the store was unavailable, later the attempt has met a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(counted => ensures counted_retry_rule(at, again, counted)))]
pub fn counted_retry(at: FailedAt, again: bool) -> Option<CountedRetry> {
    match (at, again) {
        (_, false) => None,
        (FailedAt::Opening, true) => Some(CountedRetry::Unavailable),
        (_, true) => Some(CountedRetry::Conflict),
    }
}

/// What an entry of a write says about its turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnEntry {
    Completed,
    Failed,
    Interrupted,
    Other,
}

// Rule — A stored write announces the first entry that completes, fails or interrupts a turn, and nothing when it has none.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures first_turn_end_rule(entries@, first)))]
pub fn first_turn_end(entries: &[TurnEntry]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= entries.len(), forall |i: int| 0 <= i < index ==> !ends_turn(entries@[i]), decreases entries.len() - index))]
    while index < entries.len() {
        if matches!(
            entries[index],
            TurnEntry::Completed | TurnEntry::Failed | TurnEntry::Interrupted
        ) {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// How the commit of a settlement ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementEnd {
    Stored,
    /// The log had no room. Nothing was written.
    Full,
    Refused,
}

// Rule — Only a lack of room asks for the next smaller form of a settlement. Every other end is its answer.
#[cfg_attr(verus_keep_ghost, verus_spec(smaller => ensures settles_smaller_rule(end, smaller)))]
pub fn settles_smaller(end: SettlementEnd) -> bool {
    matches!(end, SettlementEnd::Full)
}
