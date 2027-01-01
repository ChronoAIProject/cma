#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A lease record counts only for the update that it names.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures record_of_update_rule(recorded, update, found)))]
pub fn record_of_update(recorded: Option<&str>, update: &str) -> bool {
    match recorded {
        Some(recorded) => recorded == update,
        None => false,
    }
}

// Rule — An update keeps the lease that was recorded with it first. Only its first record takes the lease of the row.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures lease_to_record_rule(recorded, current, lease)))]
pub fn lease_to_record<T>(recorded: Option<T>, current: Option<T>) -> Option<T> {
    match recorded {
        Some(recorded) => Some(recorded),
        None => current,
    }
}

/// The operation lease that an Agent has now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurrentLease {
    Absent,
    /// A settled operation. Only its fence is left.
    Settled(u64),
    /// A running operation, or a value of an unknown form.
    Other,
}

// Rule — A recorded lease must still be the one of the Agent. An older checkpoint has no record: then the Agent has no lease and never had an operation, or its settled operation has the fence that the caller knows.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures replay_lease_rule(recorded, current, fence, leased, holds)))]
pub fn replay_lease_holds(
    recorded: Option<bool>,
    current: CurrentLease,
    fence: u64,
    leased: bool,
) -> bool {
    match (recorded, current) {
        (Some(same), _) => same,
        (None, CurrentLease::Absent) => fence == 0 && !leased,
        (None, CurrentLease::Settled(settled)) => fence > 0 && settled == fence,
        (None, CurrentLease::Other) => false,
    }
}

/// Which parts of the stored Agent are still those that the caller expects.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SameAgent {
    pub id: bool,
    pub created_at: bool,
    pub creation_key: bool,
    pub creation_fingerprint: bool,
    pub next_fence: bool,
    pub status: bool,
    pub stop_reason: bool,
    pub conversation: bool,
    pub generation: bool,
    pub turn_timeout: bool,
    pub active_turn: bool,
}

// Rule — A repeated checkpoint answers only for the very Agent that its caller expects: its creation, work fence, state, conversation, runtime and turn.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged => ensures replayed_agent_rule(same, unchanged)))]
pub fn replayed_agent_unchanged(same: SameAgent) -> bool {
    same.id
        && same.created_at
        && same.creation_key
        && same.creation_fingerprint
        && same.next_fence
        && same.status
        && same.stop_reason
        && same.conversation
        && same.generation
        && same.turn_timeout
        && same.active_turn
}

// Rule — A live Agent may answer. A failed one answers only for the settlement of its full log.
#[cfg_attr(verus_keep_ghost, verus_spec(answers => ensures replayable_status_rule(live, failed, capacity, answers)))]
pub fn replayable_status(live: bool, failed: bool, capacity: bool) -> bool {
    live || (failed && capacity)
}

/// Where the stored checkpoint and the repeated one stand in the log.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReplayPosition {
    /// The stored checkpoint stands at the position of the Agent.
    pub stored: bool,
    /// Moving it there gives the requested one. None without a repair.
    pub repaired: Option<bool>,
    pub closes_turn: bool,
    /// The timeout of the turn keeps new work back.
    pub timeout_blocks: bool,
    pub after: u64,
    pub last: u64,
}

// Rule — The stored checkpoint stands where the Agent is, or the requested repair moves it there. A closed turn ends at the last row of the log, and an open one is not held back by its timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures replay_position_rule(at, holds)))]
pub fn replay_position_holds(at: ReplayPosition) -> bool {
    if !at.stored && !matches!(at.repaired, Some(true)) {
        return false;
    }
    if at.closes_turn {
        at.after == at.last
    } else {
        !at.timeout_blocks
    }
}

/// Which parts of the stored checkpoint are those of the repeated one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct SameCheckpoint {
    pub update: bool,
    pub fingerprint: bool,
    pub conversation: bool,
    pub generation: bool,
    pub active_turn: bool,
    pub output: bool,
    pub outcome: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayAnswer {
    /// This update is not stored.
    New,
    /// The stored outcome is the answer.
    Recorded,
    /// The same update was stored with another content.
    Conflict,
}

// Rule — The stored outcome answers only the same update with the same content. Another update is new, and another content is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures checkpoint_answer_rule(stored, answer)))]
pub fn checkpoint_answer(stored: Option<SameCheckpoint>) -> ReplayAnswer {
    let Some(same) = stored else {
        return ReplayAnswer::New;
    };
    if !same.update {
        ReplayAnswer::New
    } else if same.fingerprint
        && same.conversation
        && same.generation
        && same.active_turn
        && same.output
        && same.outcome
    {
        ReplayAnswer::Recorded
    } else {
        ReplayAnswer::Conflict
    }
}

// Rule — A repair is answered only by a stored checkpoint that has reached the position it asks for.
#[cfg_attr(verus_keep_ghost, verus_spec(reached => ensures anchor_reached_rule(required, stored, next, reached)))]
pub fn anchor_reached(required: bool, stored: Option<u64>, next: u64) -> bool {
    if !required {
        return true;
    }
    match stored {
        Some(stored) => stored >= next,
        None => false,
    }
}

// Rule — A log in segments is read on only with exactly the requested checkpoint. Any other log is compared by its update first.
#[cfg_attr(verus_keep_ghost, verus_spec(on => ensures checkpoint_read_on_rule(segmented, same, on)))]
pub fn checkpoint_read_on(segmented: bool, same: bool) -> bool {
    !segmented || same
}
