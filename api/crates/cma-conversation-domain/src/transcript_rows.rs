//! Whether retained log rows form one ordered transcript of an Agent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transcript_rows_spec.rs");

// Rule — A transcript row belongs to the Agent, has a readable time stamp and lies after the previous row and within the verified head, when the reader names one.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures transcript_row_rule(same_agent, dated, previous, sequence, through, valid),
))]
pub fn valid_transcript_row(
    same_agent: bool,
    dated: bool,
    previous: u64,
    sequence: u64,
    through: Option<u64>,
) -> bool {
    same_agent
        && dated
        && previous < sequence
        && match through {
            Some(head) => sequence <= head,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptCreation {
    Accept,
    Foreign,
    Duplicate,
}

// Rule — Only the first row creates the Agent, once, with the Workspace and worktree that the Agent was created with.
#[cfg_attr(verus_keep_ghost, verus_spec(creation =>
    ensures transcript_creation_rule(sequence, same_lineage, seen, creation),
))]
pub fn transcript_creation(sequence: u64, same_lineage: bool, seen: bool) -> TranscriptCreation {
    if sequence != 1 || !same_lineage {
        TranscriptCreation::Foreign
    } else if seen {
        TranscriptCreation::Duplicate
    } else {
        TranscriptCreation::Accept
    }
}

// Rule — A turn starts only while no turn is open, and turns have increasing positive numbers.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures transcript_turn_rule(open, last, turn, valid),
))]
pub fn valid_transcript_turn(open: bool, last: Option<u64>, turn: u64) -> bool {
    !open
        && turn > 0
        && match last {
            Some(last) => last < turn,
            None => true,
        }
}

// Rule — A turn has one opening owner message before any agent message. Only a steering message may follow it.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures transcript_owner_rule(steering, owner, answered, valid),
))]
pub fn valid_transcript_owner(steering: bool, owner: bool, answered: bool) -> bool {
    steering || (!owner && !answered)
}

// Rule — The transcript ends in the conversation that the Agent holds: both have none, or both name the same one and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures transcript_conversation_rule(held, generation, logged, matched),
))]
pub fn transcript_matches_conversation(
    held: Option<&str>,
    generation: Option<u64>,
    logged: Option<(&str, u64)>,
) -> bool {
    match (held, generation, logged) {
        (None, None, None) => true,
        (Some(held), Some(generation), Some((id, logged))) => held == id && generation == logged,
        _ => false,
    }
}

// Rule — A queued owner message lies before the turn that its origin names. A direct one lies after the start of the turn.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures window_owner_rule(turn, owner, queued, valid),
))]
pub fn valid_window_owner(turn: u64, owner: u64, queued: Option<u64>) -> bool {
    match queued {
        Some(sequence) => sequence == owner && owner < turn,
        None => owner > turn,
    }
}

// Rule — The turn window ends at its terminal row, or just after the verified head, and holds its start and its owner message.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures window_end_rule(turn, owner, terminal, through, end),
))]
pub fn transcript_window_end(
    turn: u64,
    owner: u64,
    terminal: Option<u64>,
    through: u64,
) -> Option<u64> {
    let end = match terminal {
        Some(sequence) => sequence,
        None => through.saturating_add(1),
    };
    if end > turn && owner < end {
        Some(end)
    } else {
        None
    }
}

// Rule — A row belongs to the turn window when it lies after the previous row and before the end.
#[cfg_attr(verus_keep_ghost, verus_spec(inside =>
    ensures window_row_rule(previous, sequence, end, inside),
))]
pub fn inside_transcript_window(previous: u64, sequence: u64, end: u64) -> bool {
    previous < sequence && sequence < end
}

// Rule — At the head of the Agent, a turn without a terminal row must be the active turn. An earlier head cannot tell.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures window_active_rule(turn, through, last_seq, active, valid),
))]
pub fn valid_open_window(turn: u64, through: u64, last_seq: u64, active: Option<u64>) -> bool {
    through != last_seq || active == Some(turn)
}
