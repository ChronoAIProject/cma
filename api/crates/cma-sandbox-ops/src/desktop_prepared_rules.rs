//! Choose the original desktop progress and Agent readiness path.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("desktop_prepared_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopPreparationRoute {
    Complete,
    ReportPair,
    Wait,
    ReportAndWait,
}

/// Rule — An already prepared Agent never waits again. A Desktop request keeps its original progress reporting.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_preparation_route_rule(already_ready, desktop, result)))]
pub fn desktop_preparation_route(already_ready: bool, desktop: bool) -> DesktopPreparationRoute {
    match (already_ready, desktop) {
        (true, false) => DesktopPreparationRoute::Complete,
        (true, true) => DesktopPreparationRoute::ReportPair,
        (false, false) => DesktopPreparationRoute::Wait,
        (false, true) => DesktopPreparationRoute::ReportAndWait,
    }
}

use cma_sandbox_domain::status::AgentStatus;
use crate::lifecycle_authority_rules::{lifecycle_contextual_parent, ContextualParent};
use crate::lifecycle_provision_rules::{
    lifecycle_desktop_image, lifecycle_pool, lifecycle_ready_agent, DesktopImageChoice,
    LifecyclePool,
};

/// Rule — The original Workspace ID takes precedence over the original Sandbox ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_parent_rule(workspace, sandbox, result)))]
pub fn desktop_parent<'a>(workspace: Option<&'a str>, sandbox: Option<&'a str>) -> ContextualParent<'a> {
    lifecycle_contextual_parent(workspace, sandbox, None, "")
}

/// Rule — Only a fresh request reads a lane. Use the original Machine Included flag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_pool_rule(workspace, sandbox, machine, result)))]
pub fn desktop_pool(workspace: Option<&str>, sandbox: Option<&str>, machine: bool) -> LifecyclePool {
    lifecycle_pool(workspace.is_some() || sandbox.is_some(), machine)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopProbe {
    Available,
    Unsupported,
    TemporarilyUnavailable,
}

/// Rule — Apply the actual capability state and the original two parent fields to image selection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_probe_image_rule(probe, workspace, sandbox, result)))]
pub fn desktop_probe_image(
    probe: DesktopProbe, workspace: Option<&str>, sandbox: Option<&str>,
) -> DesktopImageChoice {
    lifecycle_desktop_image(
        matches!(probe, DesktopProbe::Available),
        matches!(probe, DesktopProbe::TemporarilyUnavailable),
        workspace.is_some() || sandbox.is_some(),
    )
}

/// Rule — Agent preparation requires a live Agent that has left Starting.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_agent_ready_rule(status, result)))]
pub fn desktop_agent_ready(status: AgentStatus) -> bool {
    lifecycle_ready_agent(status.is_live(), matches!(status, AgentStatus::Starting))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopImageAdmission<T> {
    Keep(T),
    Inspect(T),
}

/// Rule — No Desktop request bypasses capability inspection and retains the original resolved image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_image_admission_rule(requested, resolved, result)))]
pub fn desktop_image_admission<T>(requested: bool, resolved: T) -> DesktopImageAdmission<T> {
    if requested {
        DesktopImageAdmission::Inspect(resolved)
    } else {
        DesktopImageAdmission::Keep(resolved)
    }
}
