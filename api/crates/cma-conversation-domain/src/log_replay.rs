//! What a full replay of an Agent log checks before it accepts a row.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("log_replay_spec.rs");

/// What the first row of a log says about its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogOrigin {
    Accept,
    /// The row creates an Agent in another Workspace or worktree.
    Foreign,
    /// The log does not begin with a creation.
    Missing,
}

/// Why a turn may not start at a row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnStart {
    Accept,
    NoConversation,
    /// The turn does not carry the number of its row.
    Misplaced,
    /// Another turn is still open.
    Nested,
    InvalidModel,
}

// Rule — A log begins with the creation of its Agent, in the Workspace and worktree that the Agent was created with.
#[cfg_attr(verus_keep_ghost, verus_spec(origin =>
    ensures log_origin_rule(creation, origin),
))]
pub fn log_origin(creation: Option<bool>) -> LogOrigin {
    match creation {
        Some(true) => LogOrigin::Accept,
        Some(false) => LogOrigin::Foreign,
        None => LogOrigin::Missing,
    }
}

// Rule — A turn starts after a conversation was opened, at the row with its own number, while no turn is open and with a valid model. The first reason that fails is named.
#[cfg_attr(verus_keep_ghost, verus_spec(start =>
    ensures turn_start_rule(opened, named, sequence, open, model, start),
))]
pub fn turn_start(opened: bool, named: u64, sequence: u64, open: bool, model: bool) -> TurnStart {
    if !opened {
        TurnStart::NoConversation
    } else if named != sequence {
        TurnStart::Misplaced
    } else if open {
        TurnStart::Nested
    } else if !model {
        TurnStart::InvalidModel
    } else {
        TurnStart::Accept
    }
}

// Rule — The log and the durable queue agree on a message when both hold it with the same content, or when the log shows that a turn consumed it and the queue no longer holds it.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees =>
    ensures queued_row_rule(consumed, same_content, agrees),
))]
pub fn queued_row_agrees(consumed: Option<bool>, same_content: Option<bool>) -> bool {
    match (consumed, same_content) {
        (Some(_), Some(same)) => same,
        (Some(consumed), None) => consumed,
        (None, Some(_)) => false,
        (None, None) => true,
    }
}
