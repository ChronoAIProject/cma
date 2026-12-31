#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("event_followups_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageTarget {
    Active,
    Completed,
    TotalOnly,
    TurnMissing,
    TurnTokensWithoutTurn,
}

// Rule — Named usage belongs to its exact active or completed turn, with the active match winning. Unnamed usage contains no turn tokens.
#[cfg_attr(verus_keep_ghost, verus_spec(target =>
    ensures usage_target_rule(active, completed, named, turn_input, turn_output, target),
))]
pub fn select_usage_target(
    active: Option<u64>,
    completed: Option<u64>,
    named: Option<u64>,
    turn_input: u64,
    turn_output: u64,
) -> UsageTarget {
    use UsageTarget::{Active, Completed, TotalOnly, TurnMissing, TurnTokensWithoutTurn};
    match named {
        Some(_) if active == named => Active,
        Some(_) if completed == named => Completed,
        Some(_) => TurnMissing,
        None if turn_input == 0 && turn_output == 0 => TotalOnly,
        None => TurnTokensWithoutTurn,
    }
}

// Rule — A steering fence is issued at its own operation row and needs an active turn with retained owner input.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures issued_steering_rule(operation, row, active, valid),
))]
pub fn valid_issued_steering(operation: u64, row: u64, active: Option<(u64, Option<u64>)>) -> bool {
    operation == row && matches!(active, Some((_, Some(_))))
}

// Rule — Metadata belongs to the named active turn and may assign its position only once.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures turn_metadata_target_rule(active, named, valid),
))]
pub fn valid_turn_metadata_target(active: Option<(u64, Option<u64>)>, named: u64) -> bool {
    active == Some((named, None))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuedOriginEffect {
    ConsumeReference { sequence: u64, turn: u64 },
    RecordOwnerMessage { sequence: u64, turn: u64 },
}

// Rule — A queued origin retires the original reference before recording it as the new turn's owner message.
#[cfg_attr(verus_keep_ghost, verus_spec(effects =>
    ensures queued_origin_effects_rule(origin, turn, effects),
))]
pub fn plan_queued_origin_effects(
    origin: Option<u64>,
    turn: u64,
) -> Option<[QueuedOriginEffect; 2]> {
    let sequence = origin?;
    Some([
        QueuedOriginEffect::ConsumeReference { sequence, turn },
        QueuedOriginEffect::RecordOwnerMessage { sequence, turn },
    ])
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapProjection {
    InvalidSource,
    Idle,
    Add { first: u64, lost: u64 },
    Overflow { first: u64 },
}

// Rule — Only native gaps with lost frames contribute to an active turn. Keep the first position even when the new total overflows.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures gap_projection_rule(native_generation, active, row, frames, plan),
))]
pub fn plan_gap_projection(
    native_generation: Option<u64>,
    active: Option<(Option<u64>, u64)>,
    row: u64,
    frames: u64,
) -> GapProjection {
    if native_generation.is_none() || frames == 0 {
        return GapProjection::InvalidSource;
    }
    let Some((first, prior)) = active else {
        return GapProjection::Idle;
    };
    let first = first.unwrap_or(row);
    match prior.checked_add(frames) {
        Some(lost) => GapProjection::Add { first, lost },
        None => GapProjection::Overflow { first },
    }
}

// Rule — Every retained metadata pair fits its own Unicode scalar limits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures metadata_pair_rule(key, value, valid),
))]
pub fn valid_metadata_pair(key: &str, value: &str) -> bool {
    key.chars().count() <= 64 && value.chars().count() <= 512
}

// Rule — A retained turn has between one and sixteen metadata entries.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures metadata_count_rule(entries, valid),
))]
pub fn valid_metadata_count(entries: usize) -> bool {
    (1..=16).contains(&entries)
}
