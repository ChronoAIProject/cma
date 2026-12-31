//! Identity required to recover the persisted Suspend permit for a Pause.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_source_spec.rs");

// Rule — Require both parsed timestamps and an elapsed eligibility time, unless the profile explicitly keeps the Sandbox alive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_inactivity_admission(requested_at, eligible_at, always_on, result)))]
pub fn can_admit_inactivity_pause(
    requested_at: Option<u64>,
    eligible_at: Option<u64>,
    always_on: Option<bool>,
) -> bool {
    match (requested_at, eligible_at) {
        (Some(requested_at), Some(eligible_at)) => {
            eligible_at <= requested_at && always_on != Some(true)
        }
        _ => false,
    }
}

pub use crate::retained_provider_readback::rules::{
    pause_source_authority_matches, PauseReplayTarget, RetainedPauseSource,
};
