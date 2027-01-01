//! What one appended event changes besides the log itself.
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind},
};
use mongodb::{bson::Document, ClientSession};

use crate::{
    agent_log_segments::TransactionLogError, conversation_checkpoint_storage::carry_fields,
    conversation_terminal_text::rules::next_sequence,
};

#[doc(hidden)]
pub mod rules;
use rules::{carries_checkpoint, AppendedEvent};

/// Queue the suggestions of a completed turn in the transaction of its append.
/// The future is boxed, so it can move between worker threads.
pub type EnqueueSuggestions<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    &'a [AgentLogEntry],
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

#[doc(hidden)]
// formal: blocked — Name the events that an append treats apart. | layer2_core AgentLogKind | Decided by carries_checkpoint and enqueues_suggestions from this view. | agent_log_appended_event::every_event_names_what_its_append_changes
pub fn appended_event(kind: &AgentLogKind) -> AppendedEvent {
    match kind {
        AgentLogKind::AgentMessage { .. } => AppendedEvent::AgentMessage,
        AgentLogKind::AgentMessageDelta { .. } => AppendedEvent::AgentMessageDelta,
        AgentLogKind::TurnCompleted { .. } => AppendedEvent::TurnCompleted,
        _ => AppendedEvent::Other,
    }
}

// formal: core — Give the entry the position after the last one. | layer2_core AgentLogEntry | A full log is a sequence conflict. | conversation_terminal_text::rules::next_sequence
pub fn next_entry(
    current: &Agent,
    id: &AgentId,
    appended_at: &str,
    kind: &AgentLogKind,
) -> Result<AgentLogEntry, SandboxStoreError> {
    Ok(AgentLogEntry {
        agent_id: id.clone(),
        seq: next_sequence(current.conversation.last_seq)
            .ok_or(SandboxStoreError::SequenceConflict)?,
        appended_at: appended_at.to_owned(),
        kind: kind.clone(),
    })
}

// formal: core — Carry the message checkpoint with every event but a reply. | BSON encoding of a Layer 2 Agent | The checkpoint names its own rule. | agent_log_storage::appended_event::rules::carries_checkpoint
pub fn carry_checkpoint(
    entry: &AgentLogEntry,
    row: &Document,
    current: &Agent,
    next: &Agent,
    fields: &mut Document,
) -> Result<(), SandboxStoreError> {
    if carries_checkpoint(appended_event(&entry.kind)) {
        carry_fields(row, current, next, fields)?;
    }
    Ok(())
}
