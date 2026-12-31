//! What one appended event changes besides the log itself.
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind};
use mongodb::ClientSession;

use crate::agent_log_segments::TransactionLogError;

#[doc(hidden)]
pub mod rules;
use rules::AppendedEvent;

/// Queue the suggestions of a completed turn in the transaction of its append.
/// The future is boxed, so it can move between worker threads.
pub type EnqueueSuggestions<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    &'a [AgentLogEntry],
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

// formal: blocked — Name the events that an append treats apart. | layer2_core AgentLogKind | Decided by carries_checkpoint and enqueues_suggestions from this view. | agent_log_appended_event::every_event_names_what_its_append_changes
#[doc(hidden)]
pub fn appended_event(kind: &AgentLogKind) -> AppendedEvent {
    match kind {
        AgentLogKind::AgentMessage { .. } => AppendedEvent::AgentMessage,
        AgentLogKind::AgentMessageDelta { .. } => AppendedEvent::AgentMessageDelta,
        AgentLogKind::TurnCompleted { .. } => AppendedEvent::TurnCompleted,
        _ => AppendedEvent::Other,
    }
}
