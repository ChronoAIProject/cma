//! Persisted lifecycle states of a prepared reservation.

#[allow(unused_imports)]
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_state_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum WarmSandboxState {
    Preparing,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "installing"))]
    Bootstrapping,
    Ready,
    Claimed,
    Retiring,
    Retired,
}

impl WarmSandboxState {
    // Rule — Apply the exact prepared reservation state rule.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_owns_runtime_rule(self, result)))]
    pub fn owns_runtime(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Bootstrapping | Self::Ready | Self::Retiring
        )
    }

    // Rule — Apply the exact prepared reservation state rule.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_counts_toward_target_rule(self, result)))]
    pub fn counts_toward_target(self) -> bool {
        matches!(self, Self::Preparing | Self::Bootstrapping | Self::Ready)
    }
}

/// A worker can retain a live state, complete its exact step, or retire it.
// Rule — Apply the exact prepared reservation state rule.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_work_completion_rule(state, next, result)))]
pub fn can_finish_prepared_work(state: WarmSandboxState, next: WarmSandboxState) -> bool {
    use WarmSandboxState::*;
    matches!(
        (state, next),
        (Preparing, Preparing | Bootstrapping | Retiring)
            | (Bootstrapping, Bootstrapping | Ready | Retiring)
            | (Ready, Ready | Retiring)
            | (Retiring, Retiring | Retired)
    )
}
