//! Decide whether an admission binds the first message of its Agent.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What an admission does with the first message of its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentStep {
    Nothing,
    /// The message has its command already. All its rows must prove it.
    Prove,
    /// The message gets one new command.
    Bind,
}

// Rule — A message gets a new command only when it has none, and an Agent without a message needs nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures attachment_step_rule(has_message, is_bound, step)))]
pub fn attachment_step(has_message: bool, is_bound: bool) -> AttachmentStep {
    if !has_message {
        AttachmentStep::Nothing
    } else if is_bound {
        AttachmentStep::Prove
    } else {
        AttachmentStep::Bind
    }
}

// Rule — The Agent must be in exactly the startup that the admission has started, or in none when it has started none.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures attachment_startup_rule(stored, started, same)))]
pub fn same_startup(stored: Option<u64>, started: Option<u64>) -> bool {
    match (stored, started) {
        (Some(stored), Some(started)) => stored == started,
        (None, None) => true,
        _ => false,
    }
}

// Rule — A Launch moves to the next revision. The last possible one has no next.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures attachment_revision_rule(current, next)))]
pub fn next_launch_revision(current: i64) -> Option<i64> {
    current.checked_add(1)
}
