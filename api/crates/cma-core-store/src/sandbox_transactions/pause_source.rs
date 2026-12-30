//! Identity required to recover the persisted Suspend permit for a Pause.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_source_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseTarget<'a> {
    pub runtime: &'a str,
    pub boot: &'a str,
    pub home: &'a str,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseObservation<'a> {
    pub runtime: &'a str,
    pub boot: Option<&'a str>,
    pub home: &'a str,
    pub generation: Option<u64>,
    pub generation_high_water: u64,
    pub bound_image: &'a str,
    pub stored_image: Option<&'a str>,
}

// Rule — Recover the permit only for the exact pinned home, runtime, boot, generation and stored image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_suspend_source(target, actual, result)))]
pub fn matches_suspend_source(target: &PauseTarget<'_>, actual: &PauseObservation<'_>) -> bool {
    actual.runtime == target.runtime
        && matches!(actual.boot, Some(boot) if boot == target.boot)
        && actual.home == target.home
        && actual.generation == Some(target.generation)
        && actual.generation_high_water == target.generation
        && matches!(actual.stored_image, Some(image) if image == actual.bound_image)
}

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
