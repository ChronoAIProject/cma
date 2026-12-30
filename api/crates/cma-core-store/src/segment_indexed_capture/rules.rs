#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — The requested binding belongs to the captured Agent and its turn is within the snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_binding_rule(bound, captured, turn, through, result)))]
pub fn bound_turn(bound: &str, captured: &str, turn: u64, through: u64) -> bool {
    bound == captured && turn <= through
}

// Rule — A tool record must name the same call in the same turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_tool_rule(call, stored, turn, stored_turn, result)))]
pub fn tool_identity(call: &str, stored: &str, turn: u64, stored_turn: u64) -> bool {
    call == stored && turn == stored_turn
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CapturedAnchor<'a> {
    pub through: u64,
    pub active_turn: Option<u64>,
    pub generation: Option<u64>,
    pub conversation: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CheckpointAnchor<'a> {
    pub through: u64,
    pub active_turn: Option<u64>,
    pub generation: u64,
    pub conversation: &'a str,
}

// Rule — The open message is anchored to the exact captured head, turn, runtime and conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_checkpoint_rule(capture, checkpoint, result)))]
pub fn checkpoint_anchor(capture: CapturedAnchor<'_>, checkpoint: CheckpointAnchor<'_>) -> bool {
    capture.through == checkpoint.through
        && capture.active_turn == checkpoint.active_turn
        && capture.generation == Some(checkpoint.generation)
        && capture.conversation == Some(checkpoint.conversation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CaptureInterval {
    pub first: u64,
    pub last: u64,
}

// Rule — Read exactly the successors of the original cursor through the captured cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_interval_rule(original, captured, result)))]
pub fn capture_interval(original: u64, captured: u64) -> Option<CaptureInterval> {
    if original < captured {
        Some(CaptureInterval {
            first: original + 1,
            last: captured,
        })
    } else {
        None
    }
}

// Rule — An index requires a checkpoint text read exactly when its open byte count is nonzero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_text_read_rule(index_bytes, result)))]
pub fn capture_text_read(index_bytes: Option<u32>) -> Option<u32> {
    match index_bytes {
        Some(bytes) if bytes > 0 => Some(bytes),
        _ => None,
    }
}

// Rule — The published UTF-8 byte count must match the captured index exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_text_length_rule(expected, text, result)))]
pub fn capture_text_matches(expected: u32, text: &[u8]) -> bool {
    text.len() == expected as usize
}
