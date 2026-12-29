//! Decisions made from Agent and reconciliation operation facts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("operation_rules_spec.rs");

// Rule — Only the two durable runtime replacement refusals enter the replacement retry class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replaced_runtime_rule(detail, result)))]
pub fn replaced_runtime(detail: &str) -> bool {
    detail == "bound runtime process was replaced; durable recovery is pending"
        || detail == "retiring native runtime process was replaced"
}

// Rule — A persisted probe interval is identified by at least the required delay from its observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures published_probe_rule(updated, ready, interval, result)))]
pub fn published_probe(updated: u64, ready: u64, interval: u64) -> bool {
    ready.saturating_sub(updated) >= interval
}

// Rule — The first post-refusal observation has no delay; repeated stale acquisition doubles a matching retained delay, with a two-second floor and a control-specific cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_delay_rule(sampled, previous, control, result)))]
pub fn acquisition_delay(sampled: bool, previous: Option<u64>, control: bool) -> u64 {
    if !sampled {
        return 0;
    }
    let cap = if control { 4 } else { 30 };
    let delay = match previous {
        None => 2,
        Some(seconds) => seconds.saturating_mul(2).max(2),
    };
    delay.min(cap)
}

// Rule — Progress may advance both durable sequences but never regress either.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_progress_rule(original, current, result)))]
pub fn observation_progress(original: (u64, u64), current: (u64, u64)) -> bool {
    current.0 >= original.0 && current.1 >= original.1
}

// Rule — Cleanup still belongs to the exact holder with positive current custody and unexpired lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_lease_rule(holder, owner, fence, current_fence, unexpired, result)))]
pub fn cleanup_lease(
    holder: &str,
    owner: &str,
    fence: u64,
    current_fence: u64,
    unexpired: bool,
) -> bool {
    holder == owner && fence != 0 && fence == current_fence && unexpired
}

// Rule — An observed error closes admission permanently; a new operation needs a spare slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_slot_rule(error_observed, active, limit, result)))]
pub fn batch_slot(error_observed: bool, active: usize, limit: usize) -> bool {
    !error_observed && active < limit
}

// Rule — Binding hold delays start at thirty seconds, double through four attempts, and are capped at five minutes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_retry_rule(attempts, result)))]
pub fn binding_retry(attempts: u32) -> u64 {
    match attempts {
        0 | 1 => 30,
        2 => 60,
        3 => 120,
        4 => 240,
        _ => 300,
    }
}

// Rule — The direct-update lane retries with the bounded five-entry schedule.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_retry_rule(attempts, result)))]
pub fn direct_retry(attempts: u32) -> u64 {
    match attempts {
        0 | 1 => 250,
        2 => 500,
        3 => 1000,
        4 => 2000,
        _ => 5000,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QueuedUpdate<'a> {
    pub target: &'a str,
    pub started: bool,
    pub failed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ManualUpdate<'a> {
    Schedule { target: &'a str, followup: bool },
    AlreadyActiveOrOpen,
    None,
}

// Rule — An active original-image revive's retained target takes precedence. Otherwise only an unstarted, nonfailed manual request on an active or paused bound Sandbox is schedulable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manual_update_rule(followup, queued, active, paused, in_flight, retained, result)))]
pub fn manual_update<'a>(
    followup: Option<&'a str>,
    queued: Option<QueuedUpdate<'a>>,
    active: bool,
    paused: bool,
    in_flight: bool,
    retained: bool,
) -> ManualUpdate<'a> {
    if active {
        if let Some(target) = followup {
            if in_flight || !retained {
                return ManualUpdate::AlreadyActiveOrOpen;
            }
            return ManualUpdate::Schedule {
                target,
                followup: true,
            };
        }
    }
    let Some(request) = queued else {
        return ManualUpdate::None;
    };
    if request.started || request.failed || in_flight || !(active || paused) || !retained {
        ManualUpdate::AlreadyActiveOrOpen
    } else {
        ManualUpdate::Schedule {
            target: request.target,
            followup: false,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeHold {
    Startup,
    Ledger,
    Other,
}

// Rule — Only the two exact, source-owned runtime hold codes classify as holds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_hold_rule(class, result)))]
pub fn runtime_hold(class: &str) -> RuntimeHold {
    if class == "agent_runtime_startup_hold" {
        RuntimeHold::Startup
    } else if class == "agent_runtime_ledger_hold" {
        RuntimeHold::Ledger
    } else {
        RuntimeHold::Other
    }
}

// Rule — Immutable runtime skill locators must be bounded HTTPS URLs with a host, without user credentials or a fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_locator_rule(bytes, scheme, host, username_absent, password_absent, fragment_absent, result)))]
pub fn skill_locator(
    bytes: usize,
    scheme: &str,
    host: bool,
    username_absent: bool,
    password_absent: bool,
    fragment_absent: bool,
) -> bool {
    bytes <= 2048
        && scheme == "https"
        && host
        && username_absent
        && password_absent
        && fragment_absent
}

// Rule — A hold may retire only when its revision has been reached and every retained resource alias is still protected by the current Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retire_binding_hold_rule(held_revision, current_revision, exact_owner, handles, volumes, storage, claims, result)))]
pub fn retire_binding_hold(
    held_revision: u64,
    current_revision: u64,
    exact_owner: bool,
    handles: bool,
    volumes: bool,
    storage: bool,
    claims: bool,
) -> bool {
    held_revision <= current_revision && exact_owner && handles && volumes && storage && claims
}
