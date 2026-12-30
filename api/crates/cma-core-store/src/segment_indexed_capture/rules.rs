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
