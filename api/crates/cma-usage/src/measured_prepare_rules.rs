//! The closed-minute and replay coordinates for measured snapshot preparation.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_prepare_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(aligned =>
    ensures measured_prepare_boundary_rule(now, lookback, aligned)
))]
pub fn measured_prepare_boundary(now: u64, lookback: u64) -> u64 {
    let seconds = now.saturating_sub(lookback);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::arithmetic::div_mod::lemma_fundamental_div_mod(seconds as int, 60);
    }
    seconds / 60 * 60
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MeasuredPrepareMinute {
    pub minute: u64,
    pub replay: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures measured_prepare_minute_rule(now, capture_start, next_minute, replay_minute, replay_turn, selected)
))]
pub fn measured_prepare_minute(
    now: u64,
    capture_start: u64,
    next_minute: u64,
    replay_minute: u64,
    replay_turn: bool,
) -> Option<MeasuredPrepareMinute> {
    let closed_before = measured_prepare_boundary(now, 120);
    let automatic_floor = measured_prepare_boundary(now, 30 * 86_400);
    let replay_at = replay_minute.max(capture_start.max(automatic_floor));
    let replay = (replay_turn || next_minute >= closed_before) && replay_at < next_minute;
    let minute = if replay { replay_at } else { next_minute };
    if minute >= closed_before {
        return None;
    }
    Some(MeasuredPrepareMinute { minute, replay })
}
