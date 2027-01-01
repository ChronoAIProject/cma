//! Publish acknowledged checkpoint text before a lifecycle terminal event.

use layer2_core::sandbox::{
    store::{AgentMessageCheckpoint, SandboxStoreError},
    Agent, AgentLogEntry, AgentLogKind,
};

pub mod rules;

use rules::{
    closing_turn, first_terminal, last_message, message_change, next_sequence, Event, MessageChange,
};

/// Lifecycle publication can end a turn without a final runtime frame. Use
/// the validated prefix from the same transaction as the terminal log.
// formal: core — Read the validated checkpoint, compare stored evidence and splice its published text. | conversation_terminal_text::rules::first_terminal
pub fn finish_published_text(
    load_checkpoint: impl FnOnce() -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError>,
    current: &Agent,
    next: &mut Agent,
    logs: &mut Vec<AgentLogEntry>,
) -> Result<(), SandboxStoreError> {
    let Some(turn) = closing_turn(
        current.conversation.active_turn,
        next.conversation.active_turn,
    ) else {
        return Ok(());
    };
    let Some(checkpoint) = load_checkpoint()? else {
        return Ok(());
    };
    let Some(text) = checkpoint.assembly.published_text() else {
        return Ok(());
    };
    if !checkpoint.matches(current) {
        return Err(SandboxStoreError::Conflict);
    }
    let events: Vec<_> = logs
        .iter()
        .map(|entry| match entry.kind {
            AgentLogKind::TurnCompleted { turn_sequence }
            | AgentLogKind::TurnInterrupted { turn_sequence }
            | AgentLogKind::TurnFailed { turn_sequence, .. } => Event::Terminal(turn_sequence),
            AgentLogKind::AgentMessage { .. } => Event::Message,
            _ => Event::Other,
        })
        .collect();
    let position = first_terminal(&events, turn)
        .ok_or_else(|| SandboxStoreError::Corrupt("published text has no terminal turn".into()))?;
    let existing = last_message(&events[..position]).and_then(|index| match &logs[index].kind {
        AgentLogKind::AgentMessage { content } => Some(content.as_str()),
        _ => None,
    });
    match message_change(text, existing) {
        MessageChange::Retain => return Ok(()),
        MessageChange::Conflict => {
            return Err(SandboxStoreError::Corrupt(
                "terminal message differs from its published checkpoint".into(),
            ));
        }
        MessageChange::Insert => {}
    }
    let terminal = &logs[position];
    let message = AgentLogEntry {
        agent_id: current.id.clone(),
        seq: terminal.seq,
        appended_at: terminal.appended_at.clone(),
        kind: AgentLogKind::AgentMessage {
            content: text.to_owned(),
        },
    };
    for entry in &mut logs[position..] {
        entry.seq = next_sequence(entry.seq).ok_or(SandboxStoreError::SequenceConflict)?;
    }
    logs.insert(position, message);
    next.conversation.last_seq =
        next_sequence(next.conversation.last_seq).ok_or(SandboxStoreError::SequenceConflict)?;
    Ok(())
}
