//! Log rows and held state of the checkpoint that admits and dispatches input.
use crate::checkpoint::TurnOutcome;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_log_spec.rs");

/// Why a log row cannot follow the checkpoint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointRowRefusal {
    Undated,
    FenceWithoutMessage,
}

/// What an owner message is to the checkpoint.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointOwnerStep {
    Queue,
    DuplicateQueued,
    Open,
    Steer,
    Unexpected,
}

/// Why a steering fence cannot stand at its row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointFenceRefusal {
    Misplaced,
    NoNextRow,
}

/// The held facts of a checkpoint, without its texts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckpointState {
    /// The checkpoint is empty or it holds the row that created the Agent.
    pub created: bool,
    pub latest_turn: Option<u64>,
    pub active: Option<u64>,
    pub outcome: Option<TurnOutcome>,
    pub message: Option<u64>,
    pub message_role: bool,
    pub message_text: bool,
    pub owner: bool,
    pub answers: u64,
    pub lost_frames: u64,
    pub metadata: bool,
    pub fenced: bool,
    /// Whether the held time of the fence is readable.
    pub fence_dated: Option<bool>,
    pub answer_turn: Option<u64>,
    pub answer: Option<u64>,
}

/// The coordinates that a checkpoint shares with its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckpointHead {
    pub through: u64,
    pub active: Option<u64>,
    pub generation: Option<u64>,
}

// Rule — Each row has a readable time. After a steering fence only the row that the fence expects may follow.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures checkpoint_row_rule(dated, expected, sequence, accepted),
))]
pub fn accept_checkpoint_row(
    dated: bool,
    expected: Option<u64>,
    sequence: u64,
) -> Result<(), CheckpointRowRefusal> {
    if !dated {
        return Err(CheckpointRowRefusal::Undated);
    }
    match expected {
        Some(expected) if expected != sequence => Err(CheckpointRowRefusal::FenceWithoutMessage),
        _ => Ok(()),
    }
}

// Rule — Without an active turn an owner message joins the queue once. In a turn it steers after a fence, or it opens the turn before any other message.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures checkpoint_owner_rule(active, steering, queued, owner, answered, step),
))]
pub fn checkpoint_owner_step(
    active: bool,
    steering: bool,
    queued: bool,
    owner: bool,
    answered: bool,
) -> CheckpointOwnerStep {
    if !active {
        if queued {
            CheckpointOwnerStep::DuplicateQueued
        } else {
            CheckpointOwnerStep::Queue
        }
    } else if steering {
        CheckpointOwnerStep::Steer
    } else if owner || answered {
        CheckpointOwnerStep::Unexpected
    } else {
        CheckpointOwnerStep::Open
    }
}

// Rule — An agent message needs an active turn with owner input, and no steering fence may wait for its message.
#[cfg_attr(verus_keep_ghost, verus_spec(answers =>
    ensures checkpoint_answer_rule(active, owner, fenced, answers),
))]
pub fn answers_checkpoint_turn(active: bool, owner: bool, fenced: bool) -> bool {
    active && owner && !fenced
}

// Rule — A steering fence names its own row in a turn with owner input, and its message must be the next row.
#[cfg_attr(verus_keep_ghost, verus_spec(expected =>
    ensures checkpoint_fence_rule(operation, sequence, owner, expected),
))]
pub fn checkpoint_fence(
    operation: u64,
    sequence: u64,
    owner: bool,
) -> Result<u64, CheckpointFenceRefusal> {
    if operation != sequence || !owner {
        return Err(CheckpointFenceRefusal::Misplaced);
    }
    if sequence == u64::MAX {
        return Err(CheckpointFenceRefusal::NoNextRow);
    }
    Ok(sequence + 1)
}

// Rule — Every position that a checkpoint holds names a row of its log.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures log_positions_rule(through, positions@, valid),
))]
pub fn valid_log_positions(through: u64, positions: &[Option<u64>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= positions@.len(),
            forall |i: int| 0 <= i < index ==> inside_log(through, #[trigger] positions@[i]),
        decreases positions@.len() - index,
    ))]
    while index < positions.len() {
        if let Some(position) = positions[index] {
            if position == 0 || position > through {
                return false;
            }
        }
        index += 1;
    }
    true
}

// Rule — An active turn is the latest one and has no answer yet. Without an active turn nothing of a turn remains, and an answer belongs to the latest completed turn.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_state_rule(state, valid),
))]
pub fn valid_checkpoint_state(state: CheckpointState) -> bool {
    let undated = matches!(state.fence_dated, Some(false));
    if !state.created
        || undated
        || state.message.is_some() != state.message_role
        || state.fence_dated.is_some() != state.fenced
        || state.answer_turn.is_some() != state.answer.is_some()
        || state.active.is_some() != matches!(state.outcome, Some(TurnOutcome::Active))
        || (state.answers > 0 && !state.owner)
    {
        return false;
    }
    if state.active.is_some() {
        return state.active == state.latest_turn && state.answer.is_none();
    }
    let turn_remains = state.owner
        || state.lost_frames != 0
        || state.metadata
        || state.message_role
        || state.message_text
        || state.fenced;
    !turn_remains
        && match (state.answer_turn, state.answer) {
            (Some(turn), Some(answer)) => {
                turn > 0
                    && answer > turn
                    && answer <= i64::MAX as u64
                    && state.latest_turn == Some(turn)
                    && matches!(state.outcome, Some(TurnOutcome::Completed))
            }
            _ => true,
        }
}

// Rule — Every queued owner message has its own row inside the log.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures queued_rows_rule(through, rows@, valid),
))]
pub fn valid_queued_rows(through: u64, rows: &[u64]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows@.len(),
            forall |i: int| 0 <= i < index ==> 1 <= #[trigger] rows@[i] <= through,
            forall |i: int, j: int| 0 <= i < j < index ==> #[trigger] rows@[i] != #[trigger] rows@[j],
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if row == 0 || row > through {
            return false;
        }
        let mut earlier = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                earlier <= index < rows@.len(),
                row == rows@[index as int],
                forall |i: int| 0 <= i < earlier ==> #[trigger] rows@[i] != row,
            decreases index - earlier,
        ))]
        while earlier < index {
            if rows[earlier] == row {
                return false;
            }
            earlier += 1;
        }
        index += 1;
    }
    true
}

// Rule — A checkpoint describes its Agent only at the same row, turn, conversation and generation, and a waiting fence expects a later row.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures checkpoint_agent_rule(held, agent, same_conversation, expected, matched),
))]
pub fn matches_checkpoint_agent(
    held: CheckpointHead,
    agent: CheckpointHead,
    same_conversation: bool,
    expected: Option<u64>,
) -> bool {
    same_conversation
        && held.through == agent.through
        && held.active == agent.active
        && held.generation == agent.generation
        && match expected {
            Some(expected) => expected > held.through,
            None => true,
        }
}

// Rule — A log is unfinished when its turn waits for the owner message or its steering fence waits for one.
#[cfg_attr(verus_keep_ghost, verus_spec(unfinished =>
    ensures unfinished_input_rule(active, owner, fenced, unfinished),
))]
pub fn awaits_owner_input(active: bool, owner: bool, fenced: bool) -> bool {
    fenced || (active && !owner)
}
