//! Selection of a forward or replay minute from retained stream positions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_selection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_window_rule(now, result)))]
pub fn measured_window(now: u64) -> (u64, u64) {
    (
        now.saturating_sub(120) / 60 * 60,
        now.saturating_sub(30 * 86400) / 60 * 60,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeasuredMinuteSelection {
    pub minute: u64,
    pub replay: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_selection_rule(next, replay, replay_turn, capture_start, cutoff, retention_floor, result)
))]
pub fn select_measured_minute(
    next: u64,
    replay: u64,
    replay_turn: bool,
    capture_start: u64,
    cutoff: u64,
    retention_floor: u64,
) -> Option<MeasuredMinuteSelection> {
    let floor = capture_start.max(retention_floor);
    let replay_minute = replay.max(floor);
    if (replay_turn || next >= cutoff) && replay_minute < next {
        if replay_minute < cutoff {
            return Some(MeasuredMinuteSelection {
                minute: replay_minute,
                replay: true,
            });
        }
        return None;
    }
    if next < cutoff {
        Some(MeasuredMinuteSelection {
            minute: next,
            replay: false,
        })
    } else {
        None
    }
}
