//! Step outcomes and deadline sleep helpers for `LaneReleaseController`.
use std::time::Duration;

use crate::reconcile_pool_policy::PoolObservation;
use crate::warm_pool::{
    LaneRelease, WarmPoolMode, WarmPoolStatus, WarmPoolTarget, CANDIDATE_PREWARM_DEADLINE_MS,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("release_step_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const LANE_SAFETY_TICK_MS: u64 = 30_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const OVERDUE_DEADLINE_FLOOR_MS: u64 = 50;

/// Bounded fallback between event-driven passes when idle.
pub const LANE_SAFETY_TICK: Duration = Duration::from_millis(LANE_SAFETY_TICK_MS);
/// Floor for imminent or overdue candidate deadlines to avoid tight spin loops.
#[cfg(test)]
const OVERDUE_DEADLINE_FLOOR: Duration = Duration::from_millis(OVERDUE_DEADLINE_FLOOR_MS);

/// The lane controller considers generations 0 through 1,023.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RELEASE_GENERATIONS: u64 = 1_024;

/// How a stored target affects staging at its generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneGenerationStep {
    UseCurrent,
    TryNext,
    WaitingForRetirement,
    Exhausted,
}

/// Reuse a compatible generation, or wait if its aborted candidate still retires.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lane_generation_rule(current, lane, image, generation, result),
))]
pub fn lane_generation_step(
    current: Option<(&WarmPoolTarget, &str)>,
    lane: &LaneRelease,
    image: &str,
    generation: u64,
) -> LaneGenerationStep {
    let Some((target, current_image)) = current else {
        return LaneGenerationStep::UseCurrent;
    };
    let compatible = !matches!(target.status, WarmPoolStatus::Retired)
        && matches!(target.mode, WarmPoolMode::LaneDefault)
        && target.lane_machine == lane.lane.is_machine()
        && current_image == image;
    if compatible {
        if !matches!(target.status, WarmPoolStatus::Draining | WarmPoolStatus::Removing) {
            return LaneGenerationStep::UseCurrent;
        }
        if target.release_seq > lane.release_seq {
            return LaneGenerationStep::WaitingForRetirement;
        }
    }
    if generation < MAX_RELEASE_GENERATIONS - 1 {
        LaneGenerationStep::TryNext
    } else {
        LaneGenerationStep::Exhausted
    }
}

/// Report the observed ready count and whether the current provider view permits promotion.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lane_candidate_readiness_rule(observation, target_replicas, result),
))]
pub fn lane_candidate_readiness(
    observation: Option<PoolObservation>,
    target_replicas: u32,
) -> (u32, bool) {
    match observation {
        Some(observed) => (
            observed.ready_replicas,
            observed.observed && !observed.deleting && observed.ready_replicas >= target_replicas,
        ),
        None => (0, false),
    }
}

/// Keep the originally expired release suppressed while the same image and sequence are desired.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures expired_lane_release_rule(expired, release_seq, image, result),
))]
pub fn expired_lane_release_suppressed(
    expired: Option<(u64, &str)>,
    release_seq: u64,
    image: &str,
) -> bool {
    match expired {
        Some((sequence, expired_image)) => sequence == release_seq && expired_image == image,
        None => false,
    }
}

/// Resize only a serving target whose recorded replica count differs from the resolved goal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lane_default_retarget_rule(target, replicas, result),
))]
pub fn lane_default_needs_retarget(target: &WarmPoolTarget, replicas: u32) -> bool {
    target.target_replicas != replicas && target.status.accepts_claims()
}

/// Why a staged candidate was withdrawn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbortReason {
    Expired,
    Superseded,
}

/// What one lane evaluation did.
#[cfg_attr(verus_keep_ghost, verus_verify)]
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
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lane_step_label_rule(self, result)))]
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

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lane_candidate_deadline_rule(current_deadline_ms, step, now_ms, result),
))]
pub fn active_candidate_deadline_ms<E>(
    current_deadline_ms: Option<i64>,
    step: &Result<LaneStep, E>,
    now_ms: i64,
) -> Option<i64> {
    match step {
        Ok(LaneStep::Promoted { .. } | LaneStep::Aborted { .. }) => None,
        Ok(LaneStep::Staged { .. }) => {
            let deadline = now_ms as i128 + CANDIDATE_PREWARM_DEADLINE_MS as i128;
            Some(if deadline > i64::MAX as i128 {
                i64::MAX
            } else {
                deadline as i64
            })
        }
        _ => current_deadline_ms,
    }
}

// formal: core — Convert the checked millisecond delay into the timer duration. | release_step::next_sleep_ms
pub fn next_sleep_duration(now_ms: i64, earliest_deadline_ms: Option<i64>) -> Duration {
    Duration::from_millis(next_sleep_ms(now_ms, earliest_deadline_ms))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lane_sleep_rule(now_ms, earliest_deadline_ms, result)))]
pub fn next_sleep_ms(now_ms: i64, earliest_deadline_ms: Option<i64>) -> u64 {
    let Some(deadline_ms) = earliest_deadline_ms else {
        return LANE_SAFETY_TICK_MS;
    };
    let remaining = deadline_ms as i128 - now_ms as i128;
    if remaining <= OVERDUE_DEADLINE_FLOOR_MS as i128 {
        OVERDUE_DEADLINE_FLOOR_MS
    } else if remaining >= LANE_SAFETY_TICK_MS as i128 {
        LANE_SAFETY_TICK_MS
    } else {
        remaining as u64
    }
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
