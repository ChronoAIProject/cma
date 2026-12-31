//! Step outcomes and deadline sleep helpers for `LaneReleaseController`.
use std::time::Duration;

use crate::warm_pool::CANDIDATE_PREWARM_DEADLINE_MS;

/// Bounded fallback between event-driven passes when idle.
pub const LANE_SAFETY_TICK: Duration = Duration::from_secs(30);
/// Floor for imminent or overdue candidate deadlines to avoid tight spin loops.
const OVERDUE_DEADLINE_FLOOR: Duration = Duration::from_millis(50);
const LANE_SAFETY_TICK_MS: u64 = LANE_SAFETY_TICK.as_millis() as u64;
const OVERDUE_DEADLINE_FLOOR_MS: u64 = OVERDUE_DEADLINE_FLOOR.as_millis() as u64;

/// Why a staged candidate was withdrawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbortReason {
    Expired,
    Superseded,
}

/// What one lane evaluation did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaneStep {
    /// The lane serves its desired release.
    Current,
    /// This deployment serves no release on the lane.
    Unconfigured,
    Staged {
        pool_id: String,
    },
    Waiting {
        pool_id: String,
        ready: u32,
        target: u32,
    },
    Promoted {
        pool_id: String,
        superseded_pool_id: Option<String>,
    },
    Aborted {
        pool_id: String,
        reason: AbortReason,
    },
    Retargeted {
        pool_id: String,
        target_replicas: u32,
    },
    /// The desired pool still retires from an earlier attempt; it is staged once retired.
    Retiring {
        pool_id: String,
    },
    /// A fenced write lost to a newer writer; the next pass re-reads.
    Lost,
}

impl LaneStep {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Unconfigured => "unconfigured",
            Self::Staged { .. } => "staged",
            Self::Waiting { .. } => "waiting",
            Self::Promoted { .. } => "promoted",
            Self::Aborted { .. } => "aborted",
            Self::Retargeted { .. } => "retargeted",
            Self::Retiring { .. } => "retiring",
            Self::Lost => "lost",
        }
    }
}

pub fn active_candidate_deadline_ms<E>(
    current_deadline_ms: Option<i64>,
    step: &Result<LaneStep, E>,
    now_ms: i64,
) -> Option<i64> {
    match step {
        Ok(LaneStep::Promoted { .. } | LaneStep::Aborted { .. }) => None,
        Ok(LaneStep::Staged { .. }) => Some(
            (i128::from(now_ms) + i128::from(CANDIDATE_PREWARM_DEADLINE_MS)).min(i64::MAX as i128)
                as i64,
        ),
        _ => current_deadline_ms,
    }
}

pub fn next_sleep_duration(now_ms: i64, earliest_deadline_ms: Option<i64>) -> Duration {
    Duration::from_millis(next_sleep_ms(now_ms, earliest_deadline_ms))
}

pub fn next_sleep_ms(now_ms: i64, earliest_deadline_ms: Option<i64>) -> u64 {
    let Some(deadline_ms) = earliest_deadline_ms else {
        return LANE_SAFETY_TICK_MS;
    };
    let remaining = i128::from(deadline_ms) - i128::from(now_ms);
    remaining
        .max(OVERDUE_DEADLINE_FLOOR_MS as i128)
        .min(LANE_SAFETY_TICK_MS as i128) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_duration_clamps_to_earliest_candidate_deadline_with_overdue_floor() {
        assert_eq!(next_sleep_duration(10_000, None), LANE_SAFETY_TICK);
        assert_eq!(next_sleep_duration(10_000, Some(70_000)), LANE_SAFETY_TICK);
        assert_eq!(
            next_sleep_duration(10_000, Some(18_500)),
            Duration::from_millis(8_500)
        );
        assert_eq!(
            next_sleep_duration(10_000, Some(10_010)),
            OVERDUE_DEADLINE_FLOOR
        );
        assert_eq!(
            next_sleep_duration(10_000, Some(9_000)),
            OVERDUE_DEADLINE_FLOOR
        );
    }
}
