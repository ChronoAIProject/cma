//! Which appended events carry the message checkpoint and which one queues suggestions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The events that an append treats apart.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppendedEvent {
    AgentMessage,
    AgentMessageDelta,
    TurnCompleted,
    Other,
}

/// The reply itself moves the message checkpoint on its own path. Every other event carries it.
#[cfg_attr(verus_keep_ghost, verus_spec(carries => ensures appended_checkpoint_rule(event, carries)))]
pub fn carries_checkpoint(event: AppendedEvent) -> bool {
    !matches!(
        event,
        AppendedEvent::AgentMessage | AppendedEvent::AgentMessageDelta
    )
}

/// Only a completed turn asks for suggestions.
#[cfg_attr(verus_keep_ghost, verus_spec(enqueues => ensures appended_suggestion_rule(event, enqueues)))]
pub fn enqueues_suggestions(event: AppendedEvent) -> bool {
    matches!(event, AppendedEvent::TurnCompleted)
}
