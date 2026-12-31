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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedPauseSource<'a> {
    pub runtime_id: &'a str,
    pub boot_id: Option<&'a str>,
    pub home_identity: &'a str,
    pub binding_generation: Option<u64>,
    pub generation_high_water: u64,
    pub runtime_image: &'a str,
    pub stored_image: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseReplayTarget<'a> {
    pub runtime_id: &'a str,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
    pub generation: u64,
}

/// A Suspend permit can only be replayed for the retained runtime and its Home.
// Rule — A Suspend permit can only be replayed for the retained runtime and its Home.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures pause_source_authority_rule(retained, target, accepted)))]
pub fn pause_source_authority_matches(
    retained: &RetainedPauseSource<'_>,
    target: &PauseReplayTarget<'_>,
) -> bool {
    retained.runtime_id == target.runtime_id
        && matches!(retained.boot_id, Some(boot) if boot == target.boot_id)
        && retained.home_identity == target.home_identity
        && retained.binding_generation == Some(target.generation)
        && retained.generation_high_water == target.generation
        && matches!(retained.stored_image, Some(image) if image == retained.runtime_image)
}
