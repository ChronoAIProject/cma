//! Which queued input its owner may still cancel or edit before runtime dispatch.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("queued_input_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedInputActor {
    Owner,
    Channel,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedInputStatus {
    Queued,
    WaitingAction,
    Other,
}

/// The stored facts of one admitted command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueuedInput {
    pub message: bool,
    pub actor: QueuedInputActor,
    pub status: QueuedInputStatus,
    pub launch_grant: bool,
    pub continuation: bool,
    pub external_event: bool,
    pub dispatched: bool,
    pub observed: bool,
    pub failed: bool,
    pub targeted: bool,
    pub untouched: bool,
}

// Rule — A message may be cancelled before dispatch: while it is queued, or while a channel message waits for an action and no work exists.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures queued_cancellation_rule(input, allowed)))]
pub fn permits_queued_cancellation(input: QueuedInput) -> bool {
    if !input.message || input.launch_grant {
        return false;
    }
    if input.dispatched || input.observed || input.failed || input.targeted {
        return false;
    }
    match input.status {
        QueuedInputStatus::Queued => true,
        QueuedInputStatus::WaitingAction => {
            matches!(input.actor, QueuedInputActor::Channel) && input.untouched
        }
        QueuedInputStatus::Other => false,
    }
}

// Rule — Only the owner's own message may be edited, never a continuation, launch input or external event.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures queued_edit_rule(input, allowed)))]
pub fn permits_queued_edit(input: QueuedInput) -> bool {
    input.message
        && matches!(input.actor, QueuedInputActor::Owner)
        && !input.continuation
        && !input.launch_grant
        && !input.external_event
}
