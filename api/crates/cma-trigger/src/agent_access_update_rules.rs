//! Scope and delivery checks for an approved hot Agent access update.

use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_access_update_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AccessRuntime<'a> {
    pub boot: Option<&'a str>,
    pub id: &'a str,
    pub version: &'a str,
    pub generation: Option<u64>,
    pub bound_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AccessConnection<'a> {
    pub service: &'a str,
    pub id: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ApprovedAccessUpdate<'a> {
    pub runtime: AccessRuntime<'a>,
    pub operation_fence: Option<u64>,
    pub scope_revision: Option<u64>,
    pub generation_floor: u64,
    pub owner: &'a str,
    pub services: &'a [&'a str],
    pub connection: Option<AccessConnection<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedAccessScope<'a> {
    pub revision: u64,
    pub generation_floor: u64,
    pub owner: &'a str,
    pub services: &'a [&'a str],
    pub connection: Option<AccessConnection<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedAccessUpdate<'a> {
    pub runtime: Option<AccessRuntime<'a>>,
    pub status: SandboxStatus,
    pub operation: Option<(MajorOpKind, u64)>,
    pub scope: Option<ObservedAccessScope<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AccessDelivery<'a> {
    pub status: SandboxStatus,
    pub checkpoint: bool,
    pub pending_credential: bool,
    pub work_lease: bool,
    pub delivered: bool,
    pub revocation_debt: bool,
    pub credential_generation: Option<u64>,
    pub agent: &'a str,
    pub conversation: Option<&'a str>,
    pub conversation_generation: Option<u64>,
}

// Rule — Require the exact grant runtime and operation fence, then match the
// owner-approved scope at its next revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_scope_update_result(expected, observed, result)))]
pub fn access_scope_update_matches(
    expected: ApprovedAccessUpdate<'_>,
    observed: ObservedAccessUpdate<'_>,
) -> bool {
    let Some(runtime) = observed.runtime else {
        return false;
    };
    let requested = expected.runtime;
    if runtime.boot != requested.boot
        || runtime.id != requested.id
        || runtime.version != requested.version
        || runtime.generation != requested.generation
        || runtime.bound_at != requested.bound_at
    {
        return false;
    }

    let fence = match observed.operation {
        Some((_, fence)) => fence,
        None => 0,
    };
    if expected.operation_fence != Some(fence) {
        return false;
    }
    if let Some((kind, _)) = observed.operation {
        use MajorOpKind::*;
        if matches!(
            (observed.status, kind),
            (
                SandboxStatus::Provisioning,
                ClaimPreparedSandbox | ProvisionSandbox
            ) | (SandboxStatus::Pausing, PauseSandbox)
                | (SandboxStatus::Reviving, ReviveSandbox)
                | (SandboxStatus::Rotating, UpdateSandboxImage)
                | (SandboxStatus::Retiring, RetireSandbox)
        ) {
            return false;
        }
    }

    let Some(scope) = observed.scope else {
        return false;
    };
    let revision = match expected.scope_revision {
        Some(revision) => revision,
        None => 0,
    };
    if revision.checked_add(1) != Some(scope.revision)
        || scope.owner != expected.owner
        || scope.generation_floor != expected.generation_floor
    {
        return false;
    }
    if let Some(expected) = expected.connection {
        let Some(actual) = scope.connection else {
            return false;
        };
        if actual.service != expected.service || actual.id != expected.id {
            return false;
        }
    }
    crate::rules::matching_requirement_ids(expected.services, scope.services)
}

// Rule — Require both retained hot-update inputs before checking the approved scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_update_evidence_result(runtime, floor, invalid, result)))]
pub fn access_update_evidence<T, E>(
    runtime: Option<T>,
    floor: Option<u64>,
    invalid: E,
) -> Result<(T, u64), E> {
    match (runtime, floor) {
        (Some(runtime), Some(floor)) => Ok((runtime, floor)),
        _ => Err(invalid),
    }
}

// Rule — Wait for an Active Sandbox with settled work, the exact triggering
// conversation and a delivered credential above the floor. Return the original
// lease when ready, or the original conflict if it is missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_delivery_result(expected_agent, expected_conversation, floor, observed, lease, conflict, result)))]
pub fn access_delivery_lease<T, E>(
    expected_agent: &str,
    expected_conversation: &str,
    floor: u64,
    observed: AccessDelivery<'_>,
    lease: Option<T>,
    conflict: E,
) -> Result<Option<T>, E> {
    let ready = matches!(observed.status, SandboxStatus::Active)
        && !observed.checkpoint
        && !observed.pending_credential
        && !observed.work_lease
        && observed.delivered
        && !observed.revocation_debt
        && matches!(observed.credential_generation, Some(generation) if generation > floor)
        && observed.agent == expected_agent
        && observed.conversation == Some(expected_conversation)
        && matches!(observed.conversation_generation, Some(generation) if generation > 0);
    match (ready, lease) {
        (true, Some(lease)) => Ok(Some(lease)),
        (true, None) => Err(conflict),
        (false, _) => Ok(None),
    }
}
