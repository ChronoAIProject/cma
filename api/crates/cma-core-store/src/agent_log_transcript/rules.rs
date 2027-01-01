//! Which legacy rows form a trusted transcript, and when the reader falls back.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptRow {
    Created,
    Opened,
    Content,
    Other,
}

/// Every row belongs to the Agent, lies inside the authorized log, and follows the previous one.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures log_transcript_row_rule(agent, owner, sequence, previous, head, kind, accepted)))]
pub fn transcript_row(
    agent: &str,
    owner: &str,
    sequence: u64,
    previous: Option<u64>,
    head: u64,
    kind: TranscriptRow,
) -> bool {
    owner == agent
        && sequence != 0
        && sequence <= head
        && match previous {
            Some(previous) => previous < sequence,
            None => true,
        }
        && !matches!(kind, TranscriptRow::Other)
}

/// A transcript starts with the creation row. An Agent with a conversation also has its opening.
#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    requires log_transcript_opening_answers_once(first, conversation, opened),
    ensures log_transcript_opening_rule(first, conversation, opened, complete),
))]
pub fn transcript_opens<F: FnOnce() -> bool>(
    first: Option<(u64, TranscriptRow)>,
    conversation: bool,
    opened: F,
) -> bool {
    match first {
        Some((1, TranscriptRow::Created)) => !conversation || opened(),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowRefusal {
    Corrupt,
    Conflict,
    Exceeded,
    Other,
}

/// Damage, a changed log or a full bounded read leaves the answer to the complete reader.
#[cfg_attr(verus_keep_ghost, verus_spec(fallback => ensures log_transcript_fallback_rule(refusal, bounded, fallback)))]
pub fn falls_back(refusal: RowRefusal, bounded: bool) -> bool {
    match refusal {
        RowRefusal::Corrupt | RowRefusal::Conflict => true,
        RowRefusal::Exceeded => bounded,
        RowRefusal::Other => false,
    }
}

/// A transcript is built from every kind of event but the unnamed one.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures log_transcript_kind_rule(kind, kept)))]
pub fn is_transcript_kind(kind: TranscriptRow) -> bool {
    !matches!(kind, TranscriptRow::Other)
}
