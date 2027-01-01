//! Which queued input its owner may still cancel or edit before runtime dispatch.
use cma_types::resource_access::ResourceActor;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("queued_input_rules_spec.rs");

/// Every kind of stored command, by its own name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedInputCommand {
    Message,
    Steer,
    Interrupt,
    AnswerApproval,
}

/// Every stored response status, by its own name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedInputStatus {
    Queued,
    InProgress,
    WaitingAction,
    Completed,
    Failed,
    Cancelled,
}

/// The stored facts of one admitted command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueuedInput<'a> {
    pub command: QueuedInputCommand,
    pub actor: &'a ResourceActor,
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
pub fn permits_queued_cancellation(input: QueuedInput<'_>) -> bool {
    if !matches!(input.command, QueuedInputCommand::Message) || input.launch_grant {
        return false;
    }
    if input.dispatched || input.observed || input.failed || input.targeted {
        return false;
    }
    match input.status {
        QueuedInputStatus::Queued => true,
        QueuedInputStatus::WaitingAction => {
            matches!(input.actor, ResourceActor::Channel { .. }) && input.untouched
        }
        QueuedInputStatus::InProgress
        | QueuedInputStatus::Completed
        | QueuedInputStatus::Failed
        | QueuedInputStatus::Cancelled => false,
    }
}

// Rule — Only a message that a person or an API caller sent may be edited, never one from a trigger or a channel, a continuation, launch input or external event.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures queued_edit_rule(input, allowed)))]
pub fn permits_queued_edit(input: QueuedInput<'_>) -> bool {
    matches!(input.command, QueuedInputCommand::Message)
        && matches!(
            input.actor,
            ResourceActor::Human { .. } | ResourceActor::Api { .. }
        )
        && !input.continuation
        && !input.launch_grant
        && !input.external_event
}
