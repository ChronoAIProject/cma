//! Route startup binding work from the actual Sandbox and operation state.

use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::SandboxStatus,
};

use crate::{review_rules::StartupFailure, rules::same_runtime_identity};

#[cfg(verus_keep_ghost)]
use cma_sandbox_domain::lease::lease_facts;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_startup_binding_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingRoute {
    ResumeRevive,
    AdmitRevive,
    RetireHold,
    KeepImageHold,
    Inspect,
}

// Rule — Revive and Pause recovery take precedence over terminal or missing-runtime settlement, then image-update retention.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures startup_binding_route_rule(status, has_runtime, operation, route)))]
pub fn startup_binding_route(
    status: SandboxStatus,
    has_runtime: bool,
    operation: Option<MajorOpKind>,
) -> BindingRoute {
    match (status, has_runtime, operation) {
        (SandboxStatus::Reviving, false, _) => BindingRoute::ResumeRevive,
        (SandboxStatus::Paused, _, _) => BindingRoute::AdmitRevive,
        (SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired, _, _)
        | (_, false, _) => BindingRoute::RetireHold,
        (SandboxStatus::Rotating, true, Some(MajorOpKind::UpdateSandboxImage)) => {
            BindingRoute::KeepImageHold
        }
        _ => BindingRoute::Inspect,
    }
}

// Rule — Inspect only the same positive generation that is recorded on the binding.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_inspection_generation_rule(recorded, requested, matches)))]
pub fn startup_inspection_generation(recorded: Option<u64>, requested: u64) -> bool {
    requested != 0 && recorded == Some(requested)
}

/// Sandbox, provider handle, provision generation, and image digest.
pub type StartupInspectionIdentity<'a> = (&'a str, &'a str, u64, &'a str);

// Rule — A running provider observation qualifies only for the exact requested Sandbox, handle, generation and image.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_inspection_matches_rule(expected, observed, running, matches)))]
pub fn startup_inspection_matches(
    expected: StartupInspectionIdentity<'_>,
    observed: StartupInspectionIdentity<'_>,
    running: bool,
) -> bool {
    same_runtime_identity(
        expected.0, expected.1, expected.2, observed.0, observed.1, observed.2,
    ) && expected.3 == observed.3
        && running
}

// Rule — Replaced-process recovery must use the exact recorded optional lease, including expiry and raw admission fence.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_observed_lease_matches_rule(recorded, observed, matches)))]
pub fn startup_observed_lease_matches(
    recorded: Option<&ActiveOpLease>,
    observed: Option<&ActiveOpLease>,
) -> bool {
    match (recorded, observed) {
        (None, None) => true,
        (Some(recorded), Some(observed)) => observed.renews(recorded) && recorded.renews(observed),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Publication {
    Published,
    AlreadyObserved,
    Superseded,
    StaleFence,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingPublication {
    WakeAndSettle,
    Settle,
    Conflict,
}

// Rule — Wake only for a confirmed publication; an already observed binding settles quietly.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures startup_publication_effect_rule(publication, effect)))]
pub fn startup_publication_effect(publication: Publication) -> BindingPublication {
    match publication {
        Publication::Published => BindingPublication::WakeAndSettle,
        Publication::AlreadyObserved => BindingPublication::Settle,
        Publication::Superseded | Publication::StaleFence => BindingPublication::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingInspection {
    WithStatus,
    WithoutStatus,
    Missing,
    Conflict,
    Unavailable,
    OtherError,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InspectionEffect {
    Proceed,
    Raced,
    Refused,
    Unavailable,
    Propagate,
}

// Rule — Continue only with a process status. The recorded provider failure distinguishes unavailability from other inspection refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(effect => ensures startup_inspection_effect_rule(inspection, failure, effect)))]
pub fn startup_inspection_effect(
    inspection: BindingInspection,
    failure: Option<StartupFailure>,
) -> InspectionEffect {
    match (inspection, failure) {
        (BindingInspection::WithStatus, _) => InspectionEffect::Proceed,
        (BindingInspection::WithoutStatus, _) => InspectionEffect::Refused,
        (BindingInspection::Missing | BindingInspection::Conflict, _) => InspectionEffect::Raced,
        (BindingInspection::Unavailable, Some(StartupFailure::Unavailable)) => {
            InspectionEffect::Unavailable
        }
        (BindingInspection::Unavailable, Some(_)) => InspectionEffect::Refused,
        (BindingInspection::Unavailable | BindingInspection::OtherError, _) => {
            InspectionEffect::Propagate
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NativeBindingRead {
    Missing,
    Quarantined,
    Present(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NativeRefusal {
    Conflict,
    CompareRetainedBinding,
    KeepProviderRefusal,
}

// Rule — Quarantine conflicts immediately; only a newer durable record needs an exact retained-binding comparison.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures startup_native_refusal_rule(original, read, route)))]
pub fn startup_native_refusal(original: u64, read: NativeBindingRead) -> NativeRefusal {
    match read {
        NativeBindingRead::Quarantined => NativeRefusal::Conflict,
        NativeBindingRead::Present(revision) if revision > original => {
            NativeRefusal::CompareRetainedBinding
        }
        _ => NativeRefusal::KeepProviderRefusal,
    }
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingStep {
    Settled,
    AuthorityLost,
    RevisionConflict { from_publication: bool },
}

// Rule — A still-current placement retains the original conflict provenance; a lost placement returns authority loss.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures startup_conflict_step_rule(current, from_publication, step)))]
pub fn startup_conflict_step(current: bool, from_publication: bool) -> BindingStep {
    if current {
        BindingStep::RevisionConflict { from_publication }
    } else {
        BindingStep::AuthorityLost
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STARTUP_BINDING_ATTEMPTS: u8 = 3;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RefreshAction {
    Retry,
    Raced,
    RevisionChurn,
}

// Rule — Retry only the original binding; a publication conflict also requires a strictly newer revision.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures startup_refresh_action_rule(from_publication, original_binding, previous_revision, refreshed_revision, attempt, action)))]
pub fn startup_refresh_action(
    from_publication: bool,
    original_binding: bool,
    previous_revision: u64,
    refreshed_revision: u64,
    attempt: u8,
) -> RefreshAction {
    let advanced = refreshed_revision > previous_revision;
    if !original_binding || (from_publication && !advanced) {
        return RefreshAction::Raced;
    }
    if attempt < STARTUP_BINDING_ATTEMPTS {
        RefreshAction::Retry
    } else if advanced {
        RefreshAction::RevisionChurn
    } else {
        RefreshAction::Raced
    }
}

// Rule — A durable refresh must return exactly the requested Sandbox ID.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_refresh_identity_rule(expected, observed, matches)))]
pub fn startup_refresh_identity_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

// Rule — Active and Pausing require both installation and credential readiness before publication.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures startup_status_ready_rule(status, installed, credential, ready)))]
pub fn startup_status_ready(status: SandboxStatus, installed: bool, credential: bool) -> bool {
    !matches!(status, SandboxStatus::Active | SandboxStatus::Pausing) || (installed && credential)
}

// Rule — A successful recording publishes exactly when the original binding lacked a boot ID.
#[cfg_attr(verus_keep_ghost, verus_spec(publication => ensures startup_boot_publication_rule(original_boot, publication)))]
pub fn startup_boot_publication(original_boot: Option<&str>) -> Publication {
    match original_boot {
        Some(_) => Publication::AlreadyObserved,
        None => Publication::Published,
    }
}
