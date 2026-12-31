use super::FirstMessageProjection;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("event_plans_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerProjection {
    QueueFull,
    Queue { sequence: u64 },
    Duplicate,
    Initial { turn: u64, sequence: u64 },
    Steering { turn: u64, sequence: u64 },
}

// Rule — Idle owner input queues only below capacity; an active turn admits its first owner row or the fenced steering row.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures owner_projection_rule(active, steering, queued, limit, sequence, plan),
))]
pub fn plan_owner_projection(
    active: Option<(u64, Option<u64>)>,
    steering: bool,
    queued: usize,
    limit: usize,
    sequence: u64,
) -> OwnerProjection {
    match active {
        None if queued < limit => OwnerProjection::Queue { sequence },
        None => OwnerProjection::QueueFull,
        Some((turn, _)) if steering => OwnerProjection::Steering { turn, sequence },
        Some((turn, None)) => OwnerProjection::Initial { turn, sequence },
        Some((_, Some(_))) => OwnerProjection::Duplicate,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentMessageProjection {
    pub turn: u64,
    pub sequence: u64,
    pub first_assistant: u64,
    pub nonempty: bool,
}

// Rule — An agent message needs active owner input and preserves the first assistant position.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures agent_message_projection_rule(active, sequence, content, plan),
))]
pub fn plan_agent_message_projection(
    active: Option<(u64, Option<u64>, Option<u64>)>,
    sequence: u64,
    content: &str,
) -> Option<AgentMessageProjection> {
    let (turn, owner, first_assistant) = active?;
    owner?;
    let nonempty = content.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(nonblank: bool =>
            ensures nonblank == !scalar.is_whitespace(),
        ))]
        |scalar: char| !scalar.is_whitespace(),
    );
    Some(AgentMessageProjection {
        turn,
        sequence,
        first_assistant: first_assistant.unwrap_or(sequence),
        nonempty,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalLogKind<'a> {
    Completed,
    Failed { class: &'a str, detail: &'a str },
    Interrupted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalProjectionOutcome<'a> {
    Completed,
    Failed { class: &'a str, detail: &'a str },
    Interrupted,
    IncompleteOutput { lost_frames: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalProjection<'a> {
    pub end: u64,
    pub stamp: &'a str,
    pub source_completed: bool,
    pub outcome: TerminalProjectionOutcome<'a>,
}

// Rule — A terminal names the original active owner turn and keeps its recorded outcome, with lost output making only a completed turn incomplete.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures terminal_projection_rule(active, event_turn, sequence, stamp, kind, plan),
))]
pub fn plan_terminal_projection<'a>(
    active: Option<(u64, Option<u64>, u64)>,
    event_turn: u64,
    sequence: u64,
    stamp: &'a str,
    kind: TerminalLogKind<'a>,
) -> Option<TerminalProjection<'a>> {
    let (turn, owner, lost_frames) = active?;
    if turn != event_turn || owner.is_none() {
        return None;
    }
    let outcome = match kind {
        TerminalLogKind::Completed if lost_frames > 0 => {
            TerminalProjectionOutcome::IncompleteOutput { lost_frames }
        }
        TerminalLogKind::Completed => TerminalProjectionOutcome::Completed,
        TerminalLogKind::Failed { class, detail } => {
            TerminalProjectionOutcome::Failed { class, detail }
        }
        TerminalLogKind::Interrupted => TerminalProjectionOutcome::Interrupted,
    };
    Some(TerminalProjection {
        end: sequence,
        stamp,
        source_completed: matches!(kind, TerminalLogKind::Completed),
        outcome,
    })
}

/// The retained title candidate and the title eligibility of this new turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnTitleProjection {
    pub title_turn: Option<u64>,
    pub eligible: bool,
}

// Rule — Keep the first title candidate beyond setup, and qualify only direct owner turns.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures turn_title_rule(previous, turn, first_message, queued_owner, had_owner_input, plan),
))]
pub fn plan_turn_title(
    previous: Option<u64>,
    turn: u64,
    first_message: Option<FirstMessageProjection>,
    queued_owner: Option<u64>,
    had_owner_input: bool,
) -> TurnTitleProjection {
    let (setup, after_setup) = match first_message {
        Some(first) if !first.is_task => (
            true,
            matches!(first.turn_sequence, Some(boundary) if boundary < turn),
        ),
        _ => (false, true),
    };
    TurnTitleProjection {
        title_turn: match previous {
            Some(previous) => Some(previous),
            None if after_setup => Some(turn),
            None => None,
        },
        eligible: queued_owner.is_none() && (setup || !had_owner_input),
    }
}
