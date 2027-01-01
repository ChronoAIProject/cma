#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("messages_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TranscriptEvent<Text> {
    Owner(Text),
    Agent(Text),
    Start(u64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MessageAction<Text> {
    Corrupt,
    Skip,
    Owner(Text),
    Agent(Text),
}

/// Admit only evidence inside the current turn and retain each message's role and content.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_message_action_rule(turn, end, position, event, result),
))]
pub fn message_action<Text>(
    turn: u64,
    end: Option<u64>,
    position: u64,
    event: TranscriptEvent<Text>,
) -> MessageAction<Text> {
    if position < turn || matches!(end, Some(last) if position > last) {
        return MessageAction::Corrupt;
    }
    match event {
        TranscriptEvent::Owner(text) => MessageAction::Owner(text),
        TranscriptEvent::Agent(text) => MessageAction::Agent(text),
        TranscriptEvent::Start(start) if start != turn => MessageAction::Corrupt,
        TranscriptEvent::Start(_) | TranscriptEvent::Other => MessageAction::Skip,
    }
}

/// Account for the message object, mirrored agent text and their two array separators.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_bytes_rule(used, object, has_messages, mirror, result),
))]
pub fn message_bytes(
    used: usize,
    object: usize,
    has_messages: bool,
    mirror: Option<(usize, bool)>,
) -> Option<usize> {
    let object = object.checked_add(if has_messages { 1 } else { 0 })?;
    let added = match mirror {
        None => object,
        Some((text, has_agent_messages)) => {
            object.checked_add(text.checked_add(if has_agent_messages { 1 } else { 0 })?)?
        }
    };
    used.checked_add(added)
}
