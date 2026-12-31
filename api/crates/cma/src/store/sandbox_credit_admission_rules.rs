//! Select the live owner lookups that need credit evidence before a transaction.

use cma_core_store::agent_access_requests::AgentAccessPhase;
use layer2_core::sandbox::control::SandboxControl;
use layer2_core::sandbox::{SandboxOrigin, SandboxStatus};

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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fresh_grant_policy_rule(policy, result)))]
pub fn fresh_grant_policy<T>(policy: Option<&T>) -> bool {
    policy.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedGrantRequest<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub expected_revision: u64,
    pub grant: &'a str,
    pub policy_revision: u64,
    pub predecessor_uid: &'a str,
    pub predecessor_version: &'a str,
    pub predecessor_request: &'a str,
    pub predecessor_home: &'a str,
    pub predecessor_image: &'a str,
    pub predecessor_generation: u64,
    pub predecessor_journal: bool,
    pub target_image: &'a str,
    pub target_config: &'a str,
    pub journal_recovery: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_grant_credit_rule(stored, requested, has_receipt, has_abort, result)))]
pub fn retained_grant_needs_credit(
    stored: RetainedGrantRequest<'_>,
    requested: RetainedGrantRequest<'_>,
    has_receipt: bool,
    has_abort: bool,
) -> bool {
    stored.sandbox == requested.sandbox
        && stored.owner == requested.owner
        && stored.expected_revision == requested.expected_revision
        && stored.grant == requested.grant
        && stored.policy_revision == requested.policy_revision
        && stored.predecessor_uid == requested.predecessor_uid
        && stored.predecessor_version == requested.predecessor_version
        && stored.predecessor_request == requested.predecessor_request
        && stored.predecessor_home == requested.predecessor_home
        && stored.predecessor_image == requested.predecessor_image
        && stored.predecessor_generation == requested.predecessor_generation
        && stored.predecessor_journal == requested.predecessor_journal
        && stored.target_image == requested.target_image
        && stored.target_config == requested.target_config
        && stored.journal_recovery == requested.journal_recovery
        && !has_receipt
        && !has_abort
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_repair_credit_rule(observed_owner, candidate_owner, observed_origin, candidate_origin, observed_revision, expected_revision, repairable, result)))]
pub fn launch_repair_needs_credit(
    observed_owner: &str,
    candidate_owner: &str,
    observed_origin: &SandboxOrigin,
    candidate_origin: &SandboxOrigin,
    observed_revision: u64,
    expected_revision: u64,
    repairable: bool,
) -> bool {
    observed_owner == candidate_owner
        && match (observed_origin, candidate_origin) {
            (SandboxOrigin::Manual, SandboxOrigin::Manual) => true,
            (
                SandboxOrigin::Trigger {
                    launch_id: observed,
                },
                SandboxOrigin::Trigger {
                    launch_id: candidate,
                },
            )
            | (
                SandboxOrigin::Lifecycle {
                    operation_id: observed,
                },
                SandboxOrigin::Lifecycle {
                    operation_id: candidate,
                },
            ) => observed.as_str() == candidate.as_str(),
            _ => false,
        }
        && observed_revision == expected_revision
        && repairable
}
