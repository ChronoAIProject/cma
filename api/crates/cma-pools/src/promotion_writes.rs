//! Ordered writes for replacing the active default pool of one lane.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("promotion_writes_spec.rs");

use crate::warm_pool::{
    validate_status_transition, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    WarmPoolTransitionError,
};

/// Admission for either promotion path requires a candidate, an owner and a nonnegative cooldown.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures promotion_request(candidate, owner, cooldown_ms, r)))]
pub fn valid_request(candidate: &str, owner: &str, cooldown_ms: i64) -> bool {
    !candidate.is_empty() && !owner.is_empty() && cooldown_ms >= 0
}

/// Refusals encountered while validating the candidate target of a promotion.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationRefusal {
    WrongTarget,
    Transition(WarmPoolTransitionError),
}

/// A lane default serving the promoted image can be activated from Preparing
/// or can already be Active, in which case the target needs no write.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures promotion_activation(lane, target, target_image, active_image, r)))]
pub fn plan_activation(
    lane: WarmPoolLane,
    target: &WarmPoolTarget,
    target_image: &str,
    active_image: &str,
) -> Result<Option<WarmPoolStatus>, ActivationRefusal> {
    if !matches!(target.mode, WarmPoolMode::LaneDefault)
        || target.lane_machine != lane.is_machine()
        || target_image != active_image
    {
        return Err(ActivationRefusal::WrongTarget);
    }
    if matches!(target.status, WarmPoolStatus::Active) {
        return Ok(None);
    }
    match validate_status_transition(target.status, WarmPoolStatus::Active, target.active_claims) {
        Ok(()) => Ok(Some(target.status)),
        Err(error) => Err(ActivationRefusal::Transition(error)),
    }
}

/// A promotion can retire a previous selection only when it is a different pool.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures promotion_predecessor(previous, candidate, r)))]
pub fn distinct_predecessor<'a>(previous: Option<&'a str>, candidate: &str) -> Option<&'a str> {
    match previous {
        Some(id) if id != candidate => Some(id),
        _ => None,
    }
}

/// In a snapshot, only the selected predecessor in Preparing or Active can be drained.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures promotion_drain_status(id, observed, r)))]
pub fn observed_drain_status(id: &str, observed: &WarmPoolTarget) -> Option<WarmPoolStatus> {
    if observed.pool_id.as_str() == id
        && matches!(
            observed.status,
            WarmPoolStatus::Preparing | WarmPoolStatus::Active
        )
    {
        Some(observed.status)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CooldownOverflow;

/// The predecessor and cooldown to apply when draining after publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromotionDrain<'a, Guard> {
    pub pool_id: &'a str,
    /// The caller's storage guard.
    pub guard: Guard,
    pub eligible_after_ms: i64,
}

/// Calculate the actual deadline before issuing any MongoDB writes.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures promotion_drain_deadline(pool_id, guard, now_ms, cooldown_ms, r)))]
pub fn plan_drain<Guard>(
    pool_id: &str,
    guard: Guard,
    now_ms: i64,
    cooldown_ms: i64,
) -> Result<PromotionDrain<'_, Guard>, CooldownOverflow> {
    let Some(eligible_after_ms) = now_ms.checked_add(cooldown_ms) else {
        return Err(CooldownOverflow);
    };
    Ok(PromotionDrain {
        pool_id,
        guard,
        eligible_after_ms,
    })
}

/// The command sequence for publishing a lane selection and updating its targets.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromotionWrite<'a, Guard> {
    PublishLane,
    Activate {
        from: WarmPoolStatus,
        to: WarmPoolStatus,
    },
    Drain {
        pool: PromotionDrain<'a, Guard>,
        to: WarmPoolStatus,
        target_replicas: i64,
        revision_delta: i64,
    },
}

/// Execute the present entries in order: publish, activate, then drain.
#[allow(
    clippy::manual_map,
    reason = "Keep the verified command construction explicit without a separate closure contract."
)]
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures promotion_write_order(activation, drain, r)))]
pub fn plan_writes<Guard>(
    activation: Option<WarmPoolStatus>,
    drain: Option<PromotionDrain<'_, Guard>>,
) -> [Option<PromotionWrite<'_, Guard>>; 3] {
    [
        Some(PromotionWrite::PublishLane),
        match activation {
            Some(from) => Some(PromotionWrite::Activate {
                from,
                to: WarmPoolStatus::Active,
            }),
            None => None,
        },
        match drain {
            Some(pool) => Some(PromotionWrite::Drain {
                pool,
                to: WarmPoolStatus::Draining,
                target_replicas: 0,
                revision_delta: 1,
            }),
            None => None,
        },
    ]
}
