//! Select the exact active target update after reading the lane pointer.

use crate::lane_default::retarget_keeps_operator;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("lane_retarget_policy_spec.rs");

/// The actual decoded active default and operator override.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaneRetargetObservation<'a> {
    Missing,
    Selected {
        active_pool_id: Option<&'a str>,
        operator: Option<u32>,
    },
}

/// Values written to the selected Active target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LaneRetargetUpdate<'a> {
    pub pool_id: &'a str,
    pub replicas: u32,
    pub now_ms: i64,
}

/// Rule — Write only to the found default and preserve any operator-selected size.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures lane_retarget_update_rule(pool_id, replicas, now_ms, observation, result),
))]
pub fn plan_lane_retarget_update<'a>(
    pool_id: &'a str,
    replicas: u32,
    now_ms: i64,
    observation: LaneRetargetObservation<'_>,
) -> Option<LaneRetargetUpdate<'a>> {
    let LaneRetargetObservation::Selected {
        active_pool_id: Some(active),
        operator,
    } = observation
    else {
        return None;
    };
    if active != pool_id || !retarget_keeps_operator(operator, replicas) {
        return None;
    }
    Some(LaneRetargetUpdate {
        pool_id,
        replicas,
        now_ms,
    })
}
