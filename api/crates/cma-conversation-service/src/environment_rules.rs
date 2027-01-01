#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("environment_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountedHome {
    Available,
    Unsupported,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvironmentHome {
    Forbidden,
    Inactive,
    CheckMount,
    Record(MountedHome),
}

// Rule — Report authorization first, then inactivity. Only an active authorized home may be inspected.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures environment_home_rule(view_files, active, mounted, result)))]
pub fn environment_home(view_files: bool, active: bool, mounted: Option<MountedHome>) -> EnvironmentHome {
    if !view_files {
        EnvironmentHome::Forbidden
    } else if !active {
        EnvironmentHome::Inactive
    } else {
        match mounted {
            Some(state) => EnvironmentHome::Record(state),
            None => EnvironmentHome::CheckMount,
        }
    }
}

// Rule — Background observations require the browser adapter, current history permission and an active Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures environment_background_rule(adapter, history, active, result)))]
pub fn environment_background(adapter: bool, history: bool, active: bool) -> bool {
    adapter && history && active
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheObservation {
    Retain,
    Claim,
    ReadCapacity,
    Release,
    Start,
}

// Rule — A completed entry wins. Only a won claim can consume capacity for the probe.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures environment_observation_rule(observed, claimed, capacity, result)))]
pub fn environment_observation(observed: bool, claimed: Option<bool>, capacity: Option<bool>) -> CacheObservation {
    if observed {
        return CacheObservation::Retain;
    }
    match claimed {
        None => CacheObservation::Claim,
        Some(false) => CacheObservation::Retain,
        Some(true) => match capacity {
            None => CacheObservation::ReadCapacity,
            Some(false) => CacheObservation::Release,
            Some(true) => CacheObservation::Start,
        },
    }
}

// Rule — Snapshot publication requires the original runtime, home, status, credential and Agent lineage together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures environment_snapshot_rule(runtime, home, status, credential, agent, result)))]
pub fn environment_snapshot(runtime: bool, home: bool, status: bool, credential: bool, agent: bool) -> bool {
    runtime && home && status && credential && agent
}

// Rule — A temporary Browser or a temporary control observation requests another read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures environment_retry_rule(browser, control, result)))]
pub fn environment_retry(browser: bool, control: bool) -> bool {
    browser || control
}

// Rule — Keep a retry delay between two and four seconds, using the original digest byte.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures environment_retry_delay_rule(digest_byte, seconds)))]
pub fn environment_retry_delay(digest_byte: u8) -> u64 {
    2 + (digest_byte % 3) as u64
}
