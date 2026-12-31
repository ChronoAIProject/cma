//! Qualify a provider Home observation against its durable preimage.
use layer2_core::sandbox::{Sandbox, SandboxHome};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_spec.rs");

// Admitting an early Agent advances the parent's activity timestamps and revision.
// Reuse this provider result only when the rest of its preimage is unchanged.
// formal: core — Normalize only activity metadata and the previous Home before qualifying the provider observation | worker::home::home_observation_matches
pub fn retain_home_observation(
    mut observed: Sandbox,
    previous: Option<Box<SandboxHome>>,
    mut current: Sandbox,
) -> Option<Sandbox> {
    let observed_revision = observed.revision;
    let activity_current = current.last_activity_at >= observed.last_activity_at;
    let home = std::mem::replace(&mut observed.lifecycle.home, previous);
    observed.revision = current.revision;
    observed.updated_at.clone_from(&current.updated_at);
    observed
        .last_activity_at
        .clone_from(&current.last_activity_at);
    if !home_observation_matches(
        observed_revision,
        current.revision,
        activity_current,
        observed == current,
    ) {
        return None;
    }
    current.lifecycle.home = home;
    Some(current)
}

// Rule — A provider Home observation survives a nondecreasing activity revision only when its remaining preimage is unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_observation_rule(observed_revision, current_revision, activity_current, exact_preimage, result)))]
pub fn home_observation_matches(
    observed_revision: u64,
    current_revision: u64,
    activity_current: bool,
    exact_preimage: bool,
) -> bool {
    current_revision >= observed_revision && activity_current && exact_preimage
}
