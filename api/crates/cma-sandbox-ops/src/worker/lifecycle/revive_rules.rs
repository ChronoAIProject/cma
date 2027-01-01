#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_spec.rs");

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Revive selects the recorded image only if it agrees with this admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_image_rule(recorded, admitted, result)))]
pub fn select_recorded_image<'a>(recorded: Option<&'a str>, admitted: &str) -> Option<&'a str> {
    match recorded {
        Some(image) if image == admitted => Some(image),
        _ => None,
    }
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. The retained image must be specified and the successor must follow the recorded home generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_generation_rule(image, source, successor, result)))]
pub fn admits_successor(image: &str, source: u64, successor: u64) -> bool {
    !image.is_empty() && successor > source
}

/// Identity returned by the provider's stopped-predecessor lookup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoppedPredecessor<'a> {
    pub uid: &'a str,
    pub home_identity: &'a str,
    pub generation: u64,
    pub image: &'a str,
    pub resource_version: &'a str,
}

/// Original authority derived from the admitted retained runtime and home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedSource<'a> {
    pub uid: &'a str,
    pub home_identity: Option<&'a str>,
    pub generation: u64,
    pub image: Option<&'a str>,
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. Stop evidence names this exact original UID, Home, generation and recorded image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stopped_predecessor_rule(source, observed, result)))]
pub fn stopped_predecessor_matches(
    source: RetainedSource<'_>,
    observed: StoppedPredecessor<'_>,
) -> bool {
    source.uid == observed.uid
        && source.home_identity == Some(observed.home_identity)
        && source.generation == observed.generation
        && source.image == Some(observed.image)
        && !observed.resource_version.is_empty()
}

// Rule — CLAUDE.md §5, The database is the only authority. Revive effects target the admitted Sandbox and its exact reserved successor while the running slot is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures revive_authority_rule(reviving, claim_id, observed_id, reserved, dispatch, high_water, has_runtime, allowed)))]
pub fn revive_authority_matches(
    reviving: bool,
    claim_id: &str,
    observed_id: &str,
    reserved: u64,
    dispatch: u64,
    high_water: u64,
    has_runtime: bool,
) -> bool {
    reviving
        && claim_id == observed_id
        && reserved == dispatch
        && !has_runtime
        && dispatch == high_water
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PredecessorStoreFault {
    Conflict,
    NotFound,
    RetainedRuntimeUnverified,
    Unavailable,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PredecessorRefusal {
    CustodyLost,
    RetainedRuntimeUnverified,
    RetrySeconds(u64),
    Fatal,
}

// Rule — A predecessor read preserves custody loss and unverified runtime and retries only Store unavailability at one second.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures predecessor_store_refusal_rule(fault, refusal)))]
pub fn predecessor_store_refusal(fault: PredecessorStoreFault) -> PredecessorRefusal {
    match fault {
        PredecessorStoreFault::Conflict | PredecessorStoreFault::NotFound => {
            PredecessorRefusal::CustodyLost
        }
        PredecessorStoreFault::RetainedRuntimeUnverified => {
            PredecessorRefusal::RetainedRuntimeUnverified
        }
        PredecessorStoreFault::Unavailable => PredecessorRefusal::RetrySeconds(1),
        PredecessorStoreFault::Other => PredecessorRefusal::Fatal,
    }
}

// Rule — Only the original controller UID may be suspended through the retained predecessor permit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures predecessor_controller_rule(expected, controller, allowed)))]
pub fn predecessor_controller_matches(expected: &str, controller: &str) -> bool {
    expected == controller
}

// Rule — A replacement boot must be running at the original handle and differ from the recorded boot.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures predecessor_replacement_boot_rule(original_handle, original_boot, observed_handle, observed_boot, running, allowed)))]
pub fn predecessor_replacement_boot(
    original_handle: &str,
    original_boot: &str,
    observed_handle: &str,
    observed_boot: &str,
    running: bool,
) -> bool {
    original_handle == observed_handle && running && observed_boot != original_boot
}

// Rule — Recover only a currently held predecessor and keep its exact recorded boot.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures predecessor_current_boot_rule(current, boot, selected)))]
pub fn predecessor_current_boot(current: bool, boot: Option<&str>) -> Option<&str> {
    if current {
        boot
    } else {
        None
    }
}
