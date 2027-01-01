//! Decide which original native Home action may advance.

use crate::home_retirement_rules::{canary_pool_matches, cleanup_plan_committed};
use crate::runtime_authority_rules::{runtime_authority_fields_match, AuthorityField};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_home_progress_rules_spec.rs");

// Rule — Reserve only for the Sandbox named by the original Home request.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures native_home_sandbox_matches_rule(home, sandbox, allowed)))]
pub fn native_home_sandbox_matches(home: &str, sandbox: &str) -> bool {
    home == sandbox
}

// Rule — An ordinary request accepts the selected pool. A canary requires a canary pool with the exact requested image and label map.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures native_home_canary_matches_rule(image, pool, allowed)))]
pub fn native_home_canary_matches(
    image: Option<&[AuthorityField<'_>]>,
    pool: Option<(bool, &[AuthorityField<'_>])>,
) -> bool {
    canary_pool_matches(match image {
        None => None,
        Some(requested) => Some(match pool {
            None => None,
            Some((canary, selected)) => {
                Some((canary, runtime_authority_fields_match(requested, selected)))
            }
        }),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NativeHomeReservationError {
    Missing,
    Retiring,
}

// Rule — Return the original reservation only when it exists and has neither completed nor planned cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_reservation_rule(reservation, result)))]
pub fn native_home_reservation<Pool>(
    reservation: Option<(&Pool, bool, bool)>,
) -> Result<&Pool, NativeHomeReservationError> {
    match reservation {
        None => Err(NativeHomeReservationError::Missing),
        Some((_, true, _) | (_, _, true)) => Err(NativeHomeReservationError::Retiring),
        Some((pool, false, false)) => Ok(pool),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NativeHomeClaim<Claim> {
    Create,
    Observe(Claim),
    Adopt(Claim),
}

// Rule — Claim only when absent, observe the original unassigned Claim, and adopt only the original assigned Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures native_home_claim_rule(claim, action)))]
pub fn native_home_claim<Claim>(claim: Option<(Claim, bool)>) -> NativeHomeClaim<Claim> {
    match claim {
        None => NativeHomeClaim::Create,
        Some((claim, false)) => NativeHomeClaim::Observe(claim),
        Some((claim, true)) => NativeHomeClaim::Adopt(claim),
    }
}

// Rule — Use the exact deterministic allocation name only in the fenced cold Create scope.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures native_home_claim_name_rule(allocation, cold_create, name)))]
pub fn native_home_claim_name(allocation: &str, cold_create: bool) -> Option<&str> {
    if cold_create {
        Some(allocation)
    } else {
        None
    }
}

// Rule — Forward the observed Claim only when it has an assigned Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_assigned_claim_rule(claim, result)))]
pub fn native_home_assigned_claim<Claim>(claim: (Claim, bool)) -> Option<Claim> {
    match claim {
        (claim, true) => Some(claim),
        (_, false) => None,
    }
}

// Rule — Log the original assigned native Claim only at the first observation of an assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_assignment_event_rule(observed, prior_name, result)))]
pub fn native_home_assignment_event<'a, Claim>(
    observed: Option<(&'a Claim, bool, bool)>,
    prior_name: Option<&str>,
) -> Option<&'a Claim> {
    match (observed, prior_name) {
        (Some((claim, true, true)), None) => Some(claim),
        _ => None,
    }
}

// Rule — Start a provider read only while the sampled deadline has positive time remaining.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_read_due_rule(remaining_ns, result)))]
pub fn native_home_read_due(remaining_ns: Option<u128>) -> bool {
    match remaining_ns {
        Some(nanos) => nanos > 0,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NativeHomeWait {
    AfterResponse(u64),
    FromStart { delay_ms: u64, next_ms: u64 },
}

// Rule — Wait 250 ms after an initial Create response. Other reads wait from their start and double the next interval up to two seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_wait_rule(initial_create, interval, result)))]
pub fn native_home_wait(initial_create: bool, interval: u64) -> NativeHomeWait {
    if initial_create {
        NativeHomeWait::AfterResponse(250)
    } else {
        let next_ms = if interval >= 1_000 {
            2_000
        } else {
            interval * 2
        };
        NativeHomeWait::FromStart {
            delay_ms: interval,
            next_ms,
        }
    }
}

// Rule — Cleanup needs the original native reservation and stops after the recorded cleanup completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_cleanup_target_rule(reservation, result)))]
pub fn native_home_cleanup_target<Pool>(reservation: Option<(&Pool, bool)>) -> Option<&Pool> {
    match reservation {
        Some((pool, false)) => Some(pool),
        _ => None,
    }
}

// Rule — Execute only the exact cleanup that already appears in the durable Home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_cleanup_committed_rule(retained, planned, result)))]
pub fn native_home_cleanup_committed(
    retained: Option<&[AuthorityField<'_>]>,
    planned: &[AuthorityField<'_>],
) -> bool {
    cleanup_plan_committed(match retained {
        Some(recorded) => Some(runtime_authority_fields_match(recorded, planned)),
        None => None,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeProgressRefusal {
    Released,
    NativeRetiring,
}

// Rule — Refuse a released Home first, then a native Home with planned or completed cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_progress_admission_rule(released, native, result)))]
pub fn home_progress_admission(
    released: bool,
    native: Option<(bool, bool)>,
) -> Result<(), HomeProgressRefusal> {
    if released {
        Err(HomeProgressRefusal::Released)
    } else {
        match native {
            Some((true, _) | (_, true)) => Err(HomeProgressRefusal::NativeRetiring),
            _ => Ok(()),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeProgressEffect<Attachment> {
    Verify(Attachment),
    AdvanceNative,
    Prepare,
}

// Rule — Verify the original attachment if present, advance its native reservation otherwise, or prepare ordinary storage.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures home_progress_effect_rule(attachment, native, effect)))]
pub fn home_progress_effect<Attachment>(
    attachment: Option<Attachment>,
    native: bool,
) -> HomeProgressEffect<Attachment> {
    match attachment {
        Some(attachment) => HomeProgressEffect::Verify(attachment),
        None if native => HomeProgressEffect::AdvanceNative,
        None => HomeProgressEffect::Prepare,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeReleaseEffect {
    Complete,
    CleanupPending,
    Remove,
}

// Rule — Released storage is complete. An unreleased Home may remove storage only after any native cleanup completes.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures home_release_effect_rule(released, native_cleaned, effect)))]
pub fn home_release_effect(released: bool, native_cleaned: Option<bool>) -> HomeReleaseEffect {
    if released {
        HomeReleaseEffect::Complete
    } else if native_cleaned == Some(false) {
        HomeReleaseEffect::CleanupPending
    } else {
        HomeReleaseEffect::Remove
    }
}
