//! Warm Pool v2 status and retirement labels presented to operators.

use crate::warm_pool::{LaneRelease, WarmPoolStatus, WarmPoolTarget};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admin_view_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const DEGRADED: &str = "Native provider reports zero Ready members; the pool is degraded.";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AdminWatch {
    pub observed: bool,
    pub desired: u32,
    pub ready: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct AdminView<'a> {
    pub observed: bool,
    pub provider_target: Option<u32>,
    pub ready: Option<u32>,
    pub status: &'static str,
    pub retirement_status: Option<&'static str>,
    pub current_runtime: bool,
    pub error: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures admin_view_rule(target, bound, requested, watch, failure, lanes, result),
))]
pub fn project<'a>(
    target: &WarmPoolTarget,
    bound: bool,
    requested: bool,
    watch: Option<AdminWatch>,
    failure: Option<&'a str>,
    lanes: &[LaneRelease],
) -> AdminView<'a> {
    let applied = target.op_lease.is_none() && !requested && bound;
    let observed = match watch {
        Some(sample) => sample.observed && sample.desired == target.target_replicas,
        None => false,
    };
    let ready = match watch {
        Some(sample) if observed => Some(sample.ready),
        _ => None,
    };
    let provider_target = match watch {
        Some(sample) => Some(sample.desired),
        None => None,
    };
    let status = match target.status {
        WarmPoolStatus::Retired => "disabled",
        _ if failure.is_some() => "unavailable",
        _ if matches!(target.status, WarmPoolStatus::Preparing | WarmPoolStatus::Active)
            && target.target_replicas == 0 =>
        {
            "disabled"
        }
        WarmPoolStatus::Preparing => "pending",
        _ if !applied || !observed => "pending",
        _ => match (target.target_replicas, ready) {
            (0, Some(0)) => "disabled",
            (wanted, Some(count)) if wanted > 0 && count >= wanted => "ready",
            _ => "pending",
        },
    };
    let retirement_status = match target.status {
        WarmPoolStatus::Draining if applied && target.target_replicas == 0 && ready == Some(0) => {
            Some("drained")
        }
        WarmPoolStatus::Draining | WarmPoolStatus::Removing => Some("pending"),
        WarmPoolStatus::Retired => Some("drained"),
        WarmPoolStatus::Preparing | WarmPoolStatus::Active => None,
    };
    let degraded = matches!(target.status, WarmPoolStatus::Active)
        && applied
        && target.target_replicas > 0
        && ready == Some(0);
    let error = match failure {
        Some(message) => Some(message),
        None if degraded => Some(DEGRADED),
        None => None,
    };
    AdminView {
        observed,
        provider_target,
        ready,
        status,
        retirement_status,
        current_runtime: serves_lane(lanes, target.pool_id.as_str()),
        error,
    }
}

/// True when a lane's active default is this pool.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admin_serves_lane_rule(lanes, pool_id, result)))]
pub fn serves_lane(lanes: &[LaneRelease], pool_id: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 0 <= index <= lanes.len(),
            forall |prior: int| 0 <= prior < index ==> !(#[trigger] admin_lane_matches(lanes, pool_id@, prior)),
        decreases lanes.len() - index,
    ))]
    while index < lanes.len() {
        if let Some(active) = lanes[index].active_default_pool_id.as_ref() {
            if active.as_str() == pool_id {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(admin_lane_matches(lanes, pool_id@, index as int)); }
                return true;
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(!(exists |i: int| #[trigger] admin_lane_matches(lanes, pool_id@, i)));
    }
    false
}
