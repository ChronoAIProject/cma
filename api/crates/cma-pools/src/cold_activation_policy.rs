//! Decisions over the provider observation and the stored cold-pool status.

use crate::warm_pool::WarmPoolStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cold_activation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ColdProviderObservation {
    pub observed: bool,
    pub deleting: bool,
}

/// A missing, not yet observed or deleting pool cannot trigger an activation read.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures usable_cold_observation_rule(observation, r)))]
pub fn usable_cold_observation(observation: Option<ColdProviderObservation>) -> bool {
    matches!(observation, Some(ColdProviderObservation { observed: true, deleting: false }))
}

/// Only the requested target's stored Active status completes activation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cold_target_active_rule(status, r)))]
pub fn cold_target_is_active(status: Option<WarmPoolStatus>) -> bool {
    matches!(status, Some(WarmPoolStatus::Active))
}

/// Complete activation after the provider observes a usable pool and the stored target is Active.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures cold_activation_complete_rule(observation, status, result),
))]
pub fn cold_activation_complete(
    observation: Option<ColdProviderObservation>,
    status: Option<WarmPoolStatus>,
) -> bool {
    usable_cold_observation(observation) && cold_target_is_active(status)
}
