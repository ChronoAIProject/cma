//! Route startup binding work from the actual Sandbox and operation state.

use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};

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
