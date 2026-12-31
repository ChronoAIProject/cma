//! Decisions at the durable suggestion authorization and scheduling boundaries.

use cma_sandbox_domain::{profiles::sandbox::ModelAccess, status::SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("suggestion_worker_rules_spec.rs");

// Rule — The Agent, queued work and Sandbox must have the same owner.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures suggestion_owner_scope_rule(agent, work, sandbox, allowed)))]
pub fn suggestion_owner_scope(agent: &str, work: &str, sandbox: &str) -> bool {
    agent == work && agent == sandbox
}

// Rule — A readback must preserve the exact observed identity or value.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures suggestion_value_matches_rule(observed, expected, same)))]
pub fn suggestion_value_matches(observed: &str, expected: &str) -> bool {
    observed == expected
}

// Rule — Only an idle Active managed Sandbox bound to the Agent's actual generation can serve suggestions.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures suggestion_runtime_authorized_rule(status, model, in_flight, runtime, agent, allowed)))]
pub fn suggestion_runtime_authorized(
    status: SandboxStatus,
    model: ModelAccess,
    in_flight: bool,
    runtime: Option<u64>,
    agent: Option<u64>,
) -> bool {
    matches!(status, SandboxStatus::Active)
        && !in_flight
        && !matches!(model, ModelAccess::OwnCredentials)
        && runtime.is_some()
        && runtime == agent
}

// Rule — A parsed credential expiry must be strictly later than the entire generation window.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures suggestion_expiry_permits_rule(expiry, now, window, allowed)))]
pub fn suggestion_expiry_permits(expiry: Option<u64>, now: u64, window: u64) -> bool {
    match expiry {
        Some(expiry) => expiry as u128 > now as u128 + window as u128,
        None => false,
    }
}

// Rule — Continue only when the read returned the Running status.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures suggestion_running_rule(observed, running, allowed)))]
pub fn suggestion_running(observed: Option<u8>, running: u8) -> bool {
    observed == Some(running)
}

// Rule — A valid delivered credential may serve only while no service-access replacement is required.
#[cfg_attr(verus_keep_ghost, verus_spec(authorized => ensures suggestion_credential_authorized_rule(valid, delivered, scope_floor, current, authorized)))]
pub fn suggestion_credential_authorized(
    valid: bool,
    delivered: bool,
    scope_floor: u64,
    current: Option<u64>,
) -> bool {
    valid
        && delivered
        && (scope_floor == 0 || matches!(current, Some(generation) if generation > scope_floor))
}

// Rule — The scheduler admits at most two concurrent suggestion jobs.
#[cfg_attr(verus_keep_ghost, verus_spec(available => ensures suggestion_slot_available_rule(in_flight, available)))]
pub fn suggestion_slot_available(in_flight: usize) -> bool {
    in_flight < 2
}

// Rule — Only a completed successful job avoids the scheduler's unconfirmed diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(succeeded => ensures suggestion_tick_succeeded_rule(result, succeeded)))]
pub fn suggestion_tick_succeeded<T, E>(result: &Option<Result<T, E>>) -> bool {
    matches!(result, Some(Ok(_)))
}
