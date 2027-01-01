//! How stored events and outcomes of the domain are named for the proved rules of the segment readers.
use super::{
    answer::rules::{MessageEvidence, MessageRole},
    evidence::EvidenceRecord,
    transcript_materialize::{
        header::{End, Ending, Start},
        messages::TranscriptEvent,
    },
};
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, AgentTranscriptRole, AgentTurnOutcome};
use std::collections::BTreeMap;

// formal: blocked — Read the start of a turn and no other event. | Layer 2 event type | Decided by start_matches from this view. | agent_log_event_views::a_start_an_owner_text_and_metadata_come_from_their_own_event
pub fn turn_start(entry: &AgentLogEntry) -> Option<Start<'_>> {
    match &entry.kind {
        AgentLogKind::TurnStarted {
            turn_sequence,
            origin_key,
            model,
        } => Some(Start {
            sequence: *turn_sequence,
            at: &entry.appended_at,
            origin: origin_key.as_deref(),
            model: model.as_deref(),
        }),
        _ => None,
    }
}

// formal: blocked — Read the end of a turn and no other event. | Layer 2 event type | Decided by terminal_matches and preview_outcome from this view. | agent_log_event_views::an_end_is_read_as_stored
pub fn turn_end(entry: &AgentLogEntry) -> Option<(u64, End<'_>)> {
    let (turn, ending) = match &entry.kind {
        AgentLogKind::TurnCompleted { turn_sequence } => (*turn_sequence, Ending::Completed),
        AgentLogKind::TurnInterrupted { turn_sequence } => (*turn_sequence, Ending::Interrupted),
        AgentLogKind::TurnFailed {
            turn_sequence,
            failure,
        } => (
            *turn_sequence,
            Ending::Failed {
                class: &failure.class,
                detail: &failure.detail,
            },
        ),
        _ => return None,
    };
    Some((
        turn,
        End {
            at: &entry.appended_at,
            ending,
        },
    ))
}

// formal: blocked — Read the stored outcome of an ended turn. | Layer 2 turn outcome | Decided by terminal_matches and preview_outcome from this view. | agent_log_event_views::an_end_is_read_as_stored
pub fn recorded_end(outcome: &AgentTurnOutcome) -> Option<End<'_>> {
    let (at, ending) = match outcome {
        AgentTurnOutcome::Active => return None,
        AgentTurnOutcome::Completed { at } => (at, Ending::Completed),
        AgentTurnOutcome::Interrupted { at } => (at, Ending::Interrupted),
        AgentTurnOutcome::Failed { at, failure } => (
            at,
            Ending::Failed {
                class: &failure.class,
                detail: &failure.detail,
            },
        ),
    };
    Some(End { at, ending })
}

// formal: blocked — Read the time of a completed outcome and of no other. | Layer 2 turn outcome | Decided by the final-answer rule terminal_matches from this view. | agent_log_event_views::an_end_is_read_as_stored
pub fn completed_at(outcome: &AgentTurnOutcome) -> Option<&str> {
    match outcome {
        AgentTurnOutcome::Completed { at } => Some(at),
        _ => None,
    }
}

// formal: blocked — Read the turn and time of a completion event and of no other. | Layer 2 event type | Decided by the final-answer rule terminal_matches from this view. | agent_log_event_views::an_end_is_read_as_stored
pub fn completed_turn(entry: &AgentLogEntry) -> Option<(u64, &str)> {
    match &entry.kind {
        AgentLogKind::TurnCompleted { turn_sequence } => {
            Some((*turn_sequence, entry.appended_at.as_str()))
        }
        _ => None,
    }
}

// formal: blocked — Read the text of an owner message and of no other event. | Layer 2 event type | The stored text is returned unchanged. | agent_log_event_views::a_start_an_owner_text_and_metadata_come_from_their_own_event
pub fn owner_text(kind: &AgentLogKind) -> Option<&str> {
    match kind {
        AgentLogKind::OwnerMessage { content } => Some(content),
        _ => None,
    }
}

// formal: blocked — Read the metadata of a turn and of no other event. | Layer 2 event type | Decided by metadata_matches from this view. | agent_log_event_views::a_start_an_owner_text_and_metadata_come_from_their_own_event
pub fn turn_metadata(kind: &AgentLogKind) -> Option<(u64, &BTreeMap<String, String>)> {
    match kind {
        AgentLogKind::TurnMetadataSet {
            turn_sequence,
            metadata,
        } => Some((*turn_sequence, metadata)),
        _ => None,
    }
}

// formal: blocked — Read the approval that an event asks for. | Layer 2 event type | Decided by approval_row_proves from this view. | agent_log_event_views::a_start_an_owner_text_and_metadata_come_from_their_own_event
pub fn requested_approval(kind: &AgentLogKind) -> Option<&str> {
    match kind {
        AgentLogKind::ApprovalRequested { approval_id, .. } => Some(approval_id),
        _ => None,
    }
}

// formal: blocked — Name one stored event for the message rule. | Layer 2 event type | Decided by message_action from this view. | agent_log_event_views::a_transcript_takes_its_messages_from_their_own_event
pub fn transcript_event(kind: AgentLogKind) -> TranscriptEvent<String> {
    match kind {
        AgentLogKind::OwnerMessage { content } => TranscriptEvent::Owner(content),
        AgentLogKind::AgentMessage { content } => TranscriptEvent::Agent(content),
        AgentLogKind::TurnStarted { turn_sequence, .. } => TranscriptEvent::Start(turn_sequence),
        _ => TranscriptEvent::Other,
    }
}

// formal: blocked — Name the stored message record without judging its role. | Stored evidence of Layer 2 types | Decided by message_turn and preview_message from this view. | agent_log_event_views::only_a_message_record_is_message_evidence
pub fn message_evidence(record: Option<EvidenceRecord>) -> Option<MessageEvidence> {
    match record {
        Some(EvidenceRecord::Message {
            sequence,
            turn_sequence,
            role,
        }) => Some(MessageEvidence {
            sequence,
            turn: turn_sequence,
            role: match role {
                AgentTranscriptRole::Owner => MessageRole::Owner,
                AgentTranscriptRole::Agent => MessageRole::Agent,
            },
        }),
        _ => None,
    }
}
