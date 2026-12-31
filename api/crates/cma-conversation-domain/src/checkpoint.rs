//! State and effects of finishing the active owner turn in a log checkpoint.

use super::checkpoint_turn_completion;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_transition_spec.rs");

/// The author of the most recent checkpointed message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum MessageRole {
    Owner,
    Agent,
}

/// The outcome recorded by the checkpoint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum TurnOutcome {
    Completed,
    Failed,
    Interrupted,
    Active,
}

/// The checkpoint fields read or written when a turn terminates.
///
/// The fence timestamp is carried as opaque text.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckpointTurn {
    pub active_turn_sequence: Option<u64>,
    pub latest_message_sequence: Option<u64>,
    pub latest_message_role: Option<MessageRole>,
    pub latest_message_nonempty: bool,
    pub active_owner_message: bool,
    pub active_agent_message_count: u64,
    pub active_gap_frames: u64,
    pub latest_outcome: Option<TurnOutcome>,
    pub answer_turn_sequence: Option<u64>,
    pub answer_sequence: Option<u64>,
    pub steering_expected_sequence: Option<u64>,
    pub turn_metadata_set: bool,
    pub steering_fence_appended_at: Option<String>,
}

/// The terminal event does not identify an active turn with owner input.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckpointTurnMismatch;

/// Rule — Refuse a mismatched or ownerless turn without changing state. On success record the exact outcome and answer and clear all active turn evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_transition_rule(*old(turn), sequence, outcome, *final(turn), result)))]
pub fn finish_checkpoint_turn(
    turn: &mut CheckpointTurn,
    sequence: u64,
    outcome: TurnOutcome,
) -> Result<(), CheckpointTurnMismatch> {
    let Some((gap_failed, answer)) = checkpoint_turn_completion(
        sequence,
        turn.active_turn_sequence,
        turn.active_owner_message,
        matches!(outcome, TurnOutcome::Completed),
        turn.active_gap_frames,
        (
            matches!(turn.latest_message_role, Some(MessageRole::Agent)),
            turn.latest_message_nonempty,
            turn.latest_message_sequence,
        ),
    ) else {
        return Err(CheckpointTurnMismatch);
    };
    let (answer_turn_sequence, answer_sequence) = match answer {
        Some((turn_sequence, answer_sequence)) => (Some(turn_sequence), Some(answer_sequence)),
        None => (None, None),
    };
    *turn = CheckpointTurn {
        active_turn_sequence: None,
        latest_message_sequence: None,
        latest_message_role: None,
        latest_message_nonempty: false,
        active_owner_message: false,
        active_agent_message_count: 0,
        active_gap_frames: 0,
        latest_outcome: Some(if gap_failed {
            TurnOutcome::Failed
        } else {
            outcome
        }),
        answer_turn_sequence,
        answer_sequence,
        steering_expected_sequence: None,
        turn_metadata_set: false,
        steering_fence_appended_at: None,
    };
    Ok(())
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for MessageRole { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for MessageRole { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for TurnOutcome { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for TurnOutcome { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
