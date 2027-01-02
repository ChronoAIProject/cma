//! Joined decisions for retained background checkpoint and manifest validation.

use crate::background_checkpoint_validation::{
    background_capture_flags, background_capture_generation, background_capture_owner,
    background_capture_upload, background_capture_work,
};
use crate::retained_checkpoint_validation::{checkpoint_history_epoch, checkpoint_manifest_matches};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_checkpoint_callers_spec.rs");

/// Observations from the retained background checkpoint and its parent Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BackgroundCheckpointFacts<'a> {
    pub home_sandbox: &'a str,
    pub sandbox: &'a str,
    pub epoch: u64,
    pub high_water: u64,
    pub capture: &'a str,
    pub expected_capture: &'a str,
    pub started_at: Option<u64>,
    pub ready_at: Option<u64>,
    pub next_fence: u64,
    pub lease: Option<(&'a str, u64, Option<u64>)>,
    pub published: bool,
    pub cancelled: bool,
    pub generation: Option<u64>,
}

// Rule — Require the exact checkpoint authority, its original work lease, coherent flags and a live generation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == background_checkpoint_facts_rule(facts)
))]
pub fn background_checkpoint_facts_valid(facts: BackgroundCheckpointFacts<'_>) -> bool {
    background_capture_owner(
        facts.home_sandbox,
        facts.sandbox,
        facts.epoch,
        facts.high_water,
        facts.capture,
        facts.expected_capture,
    ) && background_capture_work(facts.started_at, facts.ready_at, facts.next_fence, facts.lease)
        && background_capture_flags(facts.published, facts.cancelled)
        && background_capture_generation(facts.generation).is_some()
}

// Rule — Validate the original snapshot receipt before selecting a ready export.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checked_background_snapshot_rule(observed, result)
))]
pub fn checked_background_snapshot<E>(
    observed: Option<(Result<(), E>, bool)>,
) -> Result<bool, E> {
    match observed {
        None => Ok(false),
        Some((checked, ready)) => {
            checked?;
            Ok(ready)
        }
    }
}

// Rule — A stored upload requires the original Job to be ready before validating its receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checked_background_upload_rule(uploaded, job_ready, invalid, result)
))]
pub fn checked_background_upload<T, E>(
    uploaded: Option<T>,
    job_ready: Option<bool>,
    invalid: E,
) -> Result<Option<T>, E> {
    if uploaded.is_some() && !background_capture_upload(job_ready) {
        return Err(invalid);
    }
    Ok(uploaded)
}

// Rule — Preserve framing failures and require the computed manifest of the original record.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checked_checkpoint_manifest_rule(computed, retained, invalid, result)
))]
pub fn checked_checkpoint_manifest<E>(
    computed: Result<String, E>,
    retained: &str,
    invalid: E,
) -> Result<(), E> {
    let digest = computed?;
    if !checkpoint_manifest_matches(digest.as_str(), retained) {
        return Err(invalid);
    }
    Ok(())
}
// Rule — Preserve the previous checkpoint's validation error before requiring its strictly older epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checked_checkpoint_history_rule(latest, previous, invalid, result)
))]
pub fn checked_checkpoint_history<E>(
    latest: Option<u64>,
    previous: Option<(u64, Result<(), E>)>,
    invalid: E,
) -> Result<(), E> {
    if let Some((epoch, result)) = previous {
        result?;
        if !checkpoint_history_epoch(latest, epoch) {
            return Err(invalid);
        }
    }
    Ok(())
}
