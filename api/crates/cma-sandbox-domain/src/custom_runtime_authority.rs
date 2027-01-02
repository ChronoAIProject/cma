//! Original failed allocation selection before retained runtime and Home reads.

use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custom_runtime_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacyRecoveryCoordinates<'a> {
    pub status: SandboxStatus,
    pub has_runtime: bool,
    pub has_operation: bool,
    pub has_work_lease: bool,
    pub failure_class: Option<&'a str>,
    pub has_failed_provision: bool,
    pub has_runtime_provision: bool,
    pub has_home_recovery: bool,
    pub has_checkpoint: bool,
    pub has_recovery: bool,
    pub recovery_attempted: bool,
    pub suspended_generation: Option<u64>,
    pub high_water: u64,
}

/// Preselect the original failed allocation coordinates before reading the
/// independent retained runtime and Home eligibility.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures legacy_recovery_coordinates_rule(coordinates, eligible),
))]
pub fn legacy_recovery_coordinates(coordinates: LegacyRecoveryCoordinates<'_>) -> bool {
    let Some(failure_class) = coordinates.failure_class else {
        return false;
    };
    let Some(generation) = coordinates.suspended_generation else {
        return false;
    };
    matches!(coordinates.status, SandboxStatus::Failed)
        && !coordinates.has_runtime
        && !coordinates.has_operation
        && !coordinates.has_work_lease
        && failure_class == "provisioning_failed"
        && !coordinates.has_failed_provision
        && !coordinates.has_runtime_provision
        && !coordinates.has_home_recovery
        && !coordinates.has_checkpoint
        && !coordinates.has_recovery
        && !coordinates.recovery_attempted
        && generation > 0
        && generation < coordinates.high_water
}
