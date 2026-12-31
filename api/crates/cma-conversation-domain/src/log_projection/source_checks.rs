#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_checks_spec.rs");

// ECMA-262 §21.1.2.6 defines Number.MAX_SAFE_INTEGER as 2^53 - 1.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const MAX_SAFE_SOURCE_SEQUENCE: u64 = 9_007_199_254_740_991;

// Rule — An observable row belongs to the selected Agent and occupies the next safe source position.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures observed_position_rule(agent, row_agent, through, sequence, valid),
))]
pub fn valid_observed_position(agent: &str, row_agent: &str, through: u64, sequence: u64) -> bool {
    agent == row_agent
        && through.checked_add(1) == Some(sequence)
        && sequence <= MAX_SAFE_SOURCE_SEQUENCE
}

// Rule — The next row of the original Agent has a source stamp that parses as whole-second UTC.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures observed_source_rule(agent, row_agent, through, sequence, dated, valid),
))]
pub fn valid_observed_source(
    agent: &str,
    row_agent: &str,
    through: u64,
    sequence: u64,
    dated: bool,
) -> bool {
    valid_observed_position(agent, row_agent, through, sequence) && dated
}

// Rule — An outstanding steering fence consumes the immediately following owner message at the same stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures steering_successor_rule(fence, sequence, stamp, owner_message, valid),
))]
pub fn valid_steering_successor(
    fence: Option<(u64, &str)>,
    sequence: u64,
    stamp: &str,
    owner_message: bool,
) -> bool {
    match fence {
        Some((position, fence_stamp)) => {
            position.checked_add(1) == Some(sequence) && fence_stamp == stamp && owner_message
        }
        None => true,
    }
}

// Rule — The certified identity is absent before the first open and otherwise names the highest distinct native generation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures generation_projection_rule(opened, retired, latest, valid),
))]
pub fn valid_generation_projection(opened: u64, retired: u64, latest: Option<u64>) -> bool {
    let maximum = if opened >= retired { opened } else { retired };
    if maximum == 0 {
        return latest.is_none();
    }
    opened != 0
        && opened != retired
        && maximum <= MAX_SAFE_SOURCE_SEQUENCE
        && latest == Some(maximum)
}

// Rule — Opening a native generation requires an idle conversation and a positive generation above its previous one.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures next_native_open_rule(active, previous, generation, valid),
))]
pub fn valid_native_open_generation(
    active: Option<u64>,
    previous: Option<u64>,
    generation: u64,
) -> bool {
    active.is_none()
        && generation > 0
        && match previous {
            Some(previous) => generation > previous,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeRetirement {
    MissingIdentity,
    Refused,
    Advance { generation: u64 },
}

// Rule — An idle native identity may retire only from the named generation to its exact successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures native_retirement_rule(active, current, previous, generation, result),
))]
pub fn plan_native_retirement(
    active: Option<u64>,
    current: Option<u64>,
    previous: u64,
    generation: u64,
) -> NativeRetirement {
    match current {
        None => NativeRetirement::MissingIdentity,
        Some(current)
            if active.is_none()
                && current == previous
                && previous.checked_add(1) == Some(generation) =>
        {
            NativeRetirement::Advance { generation }
        }
        Some(_) => NativeRetirement::Refused,
    }
}

/// Original retained pre-write failure and its source stamp.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct PrewriteEvidence<'a> {
    pub operation: u64,
    pub source: u64,
    pub stamp: &'a str,
}

// Rule — A retained pre-write failure belongs to the next turn after the operation and immediately precedes the failure at the same stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures failed_turn_prewrite_rule(previous, turn, source, stamp, result),
))]
pub fn failed_turn_prewrite(
    previous: Option<PrewriteEvidence<'_>>,
    turn: u64,
    source: u64,
    stamp: &str,
) -> Option<u64> {
    let previous = previous?;
    if previous.operation.checked_add(1) == Some(turn)
        && previous.source.checked_add(1) == Some(source)
        && previous.stamp == stamp
    {
        Some(previous.source)
    } else {
        None
    }
}

// Rule — Pending pre-write evidence must be at the captured head and name the operation immediately before the active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures pending_prewrite_position_rule(operation, source, head, active, valid),
))]
pub fn valid_pending_prewrite_position(
    operation: u64,
    source: u64,
    head: u64,
    active: Option<u64>,
) -> bool {
    source == head && active.is_some() && operation.checked_add(1) == active
}

// Rule — A pending failure names the active turn's preceding operation at the exact head and its stamp parses as UTC.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures pending_prewrite_source_rule(pending, dated, head, active, valid),
))]
pub fn valid_pending_prewrite_source(
    pending: Option<PrewriteEvidence<'_>>,
    dated: bool,
    head: u64,
    active: Option<u64>,
) -> bool {
    match pending {
        Some(record) => {
            valid_pending_prewrite_position(record.operation, record.source, head, active) && dated
        }
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseTurn {
    Active,
    Completed,
    None,
}

// Rule — Update the exact latest turn, with a present active turn taking precedence over the completed turn.
#[cfg_attr(verus_keep_ghost, verus_spec(target =>
    ensures response_turn_rule(active, completed, latest, target),
))]
pub fn select_response_turn(
    active: Option<u64>,
    completed: Option<u64>,
    latest: Option<u64>,
) -> ResponseTurn {
    match active {
        Some(active) if latest == Some(active) => ResponseTurn::Active,
        Some(_) => ResponseTurn::None,
        None if completed.is_some() && completed == latest => ResponseTurn::Completed,
        None => ResponseTurn::None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum ResponseEvidenceEvent {
    Approval,
    Usage {
        input: u64,
        output: u64,
    },
    TurnUsage {
        turn: Option<u64>,
        input: u64,
        output: u64,
    },
    PrewriteFailure(u64),
    TurnFailed(u64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum ResponseEvidenceEffect<'a> {
    Unchanged,
    Approval {
        sequence: u64,
    },
    Usage {
        turn: u64,
        sequence: u64,
        input: u64,
        output: u64,
    },
    RememberPrewrite(PrewriteEvidence<'a>),
    AttachPrewrite(Option<u64>),
}

// Rule — Record only evidence belonging to the selected turn, with the original source fields.
#[cfg_attr(verus_keep_ghost, verus_spec(effect =>
    ensures response_evidence_rule(turn, end, event, sequence, stamp, previous, effect),
))]
pub fn plan_response_evidence<'a>(
    turn: u64,
    end: Option<u64>,
    event: ResponseEvidenceEvent,
    sequence: u64,
    stamp: &'a str,
    previous: Option<PrewriteEvidence<'_>>,
) -> ResponseEvidenceEffect<'a> {
    use ResponseEvidenceEffect as Effect;
    use ResponseEvidenceEvent as Event;

    match event {
        Event::Approval if end.is_none() => Effect::Approval { sequence },
        Event::Usage { input, output } => Effect::Usage {
            turn,
            sequence,
            input,
            output,
        },
        Event::TurnUsage {
            turn: Some(named),
            input,
            output,
        } if named == turn => Effect::Usage {
            turn,
            sequence,
            input,
            output,
        },
        Event::PrewriteFailure(operation)
            if end.is_none() && operation.checked_add(1) == Some(turn) =>
        {
            Effect::RememberPrewrite(PrewriteEvidence {
                operation,
                source: sequence,
                stamp,
            })
        }
        Event::TurnFailed(named) if named == turn => {
            Effect::AttachPrewrite(failed_turn_prewrite(previous, turn, sequence, stamp))
        }
        _ => Effect::Unchanged,
    }
}

/// Exact aggregate and retained positions for the turn, title, and task heads.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ProjectionHead {
    pub through: u64,
    pub source_head: u64,
    pub source_active: Option<u64>,
    pub active: Option<u64>,
    pub completed: Option<u64>,
    pub latest: Option<u64>,
    pub title: Option<u64>,
    pub task_status: Option<u64>,
    pub steering: Option<u64>,
}

// Rule — The projection covers the captured head, has no outstanding steering fence, and certifies its turn, title, and task positions.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures projection_head_rule(view, valid)))]
pub fn valid_projection_head(view: ProjectionHead) -> bool {
    let projected_latest = match view.active {
        Some(turn) => Some(turn),
        None => view.completed,
    };
    if view.through != view.source_head
        || view.steering.is_some()
        || view.active != view.source_active
        || view.latest != projected_latest
    {
        return false;
    }
    if let Some(latest) = view.latest {
        if latest == 0 || latest > view.through {
            return false;
        }
    }
    if let Some(title) = view.title {
        if title == 0 || !matches!(view.latest, Some(latest) if latest >= title) {
            return false;
        }
    }
    match view.task_status {
        Some(status) => {
            status > 0
                && status <= view.through
                && !matches!(view.latest, Some(latest) if latest > status)
        }
        None => view.through == 0,
    }
}

// Rule — Command, plan and metadata references are committed, and a plan belongs strictly after the active turn begins.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures projection_followups_rule(through, active, commands, plan, metadata, valid),
))]
pub fn valid_projection_followups(
    through: u64,
    active: Option<u64>,
    commands: Option<u64>,
    plan: Option<u64>,
    metadata: Option<u64>,
) -> bool {
    if matches!(commands, Some(sequence) if sequence == 0 || sequence > through)
        || matches!(metadata, Some(sequence) if sequence == 0 || sequence > through)
    {
        return false;
    }
    match plan {
        Some(sequence) => {
            sequence > 0 && sequence <= through && matches!(active, Some(turn) if turn < sequence)
        }
        None => true,
    }
}

// Rule — Completed facts have a terminal, belong to the latest history and strictly precede any active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures completed_projection_rule(turn, terminal, latest, active, valid),
))]
pub fn valid_completed_projection(
    turn: u64,
    terminal: Option<u64>,
    latest: Option<u64>,
    active: Option<u64>,
) -> bool {
    terminal.is_some()
        && matches!(latest, Some(latest) if turn <= latest)
        && !matches!(active, Some(active) if active <= turn)
}

/// The decision before asking the Agent to certify an unpublished first open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeProjection {
    Confirmed,
    ValidateUnpublished,
    Duplicate,
    Mismatch,
}

// Rule — Match the exact published identity, or defer certification only for one nonblank unpublished first-generation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures native_projection_rule(source_id, source_generation, logged, duplicate, result),
))]
pub fn select_native_projection(
    source_id: Option<&str>,
    source_generation: Option<u64>,
    logged: Option<(&str, u64)>,
    duplicate: bool,
) -> NativeProjection {
    use NativeProjection::{Confirmed, Duplicate, Mismatch, ValidateUnpublished};

    match (source_id, source_generation, logged) {
        (Some(id), Some(generation), Some((logged, logged_generation)))
            if id == logged && generation == logged_generation =>
        {
            Confirmed
        }
        (Some(id), Some(1), None)
            if id.chars().any(
                #[cfg_attr(verus_keep_ghost, verus_spec(nonblank: bool => ensures nonblank == !character.is_whitespace()))]
                |character: char| !character.is_whitespace(),
            ) =>
        {
            if duplicate {
                Duplicate
            } else {
                ValidateUnpublished
            }
        }
        (None, _, None) | (_, None, None) => Confirmed,
        _ => Mismatch,
    }
}
