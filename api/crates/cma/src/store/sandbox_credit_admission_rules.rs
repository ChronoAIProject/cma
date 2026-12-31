//! Select the live owner lookups that need credit evidence before a transaction.

use cma_core_store::agent_access_requests::AgentAccessPhase;
use layer2_core::sandbox::control::SandboxControl;
use layer2_core::sandbox::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_credit_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_control_rule(command, result)))]
pub fn is_revive_control(command: SandboxControl) -> bool {
    matches!(command, SandboxControl::Revive)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_credit_target_rule(command, status, result)))]
pub fn control_credit_target(command: SandboxControl, status: SandboxStatus) -> bool {
    is_revive_control(command) && matches!(status, SandboxStatus::Paused | SandboxStatus::Pausing)
}

/// A failed read supplies no evidence that the request is new.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fresh_credit_lookup_rule(lookup, result)))]
pub fn fresh_credit_lookup<T, E>(lookup: &Result<Option<T>, E>) -> bool {
    matches!(lookup, Ok(None))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_revival_credit_rule(phase, operation, result)))]
pub fn access_revival_needs_credit(phase: AgentAccessPhase, operation: Option<&str>) -> bool {
    matches!(phase, AgentAccessPhase::Reviving) && operation.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MaintenanceImage<'a> {
    Inactivity,
    Rotation(&'a str),
    FleetRotation(&'a str),
    Custom(&'a str),
    RetainedTransition,
    RetainedTransitionAbort,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_image_rule(request, result)))]
pub fn maintenance_image_target(request: MaintenanceImage<'_>) -> Option<&str> {
    match request {
        MaintenanceImage::Rotation(image)
        | MaintenanceImage::FleetRotation(image)
        | MaintenanceImage::Custom(image) => Some(image),
        MaintenanceImage::Inactivity
        | MaintenanceImage::RetainedTransition
        | MaintenanceImage::RetainedTransitionAbort => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rotation_credit_rule(target, status, result)))]
pub fn rotation_needs_credit(target: Option<&str>, status: SandboxStatus) -> bool {
    target.is_some() && matches!(status, SandboxStatus::Active | SandboxStatus::Paused)
}
