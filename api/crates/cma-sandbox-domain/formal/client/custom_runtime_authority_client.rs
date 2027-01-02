use cma_sandbox_domain::custom_runtime_authority::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_legacy_recovery_coordinates() {
    let eligible = LegacyRecoveryCoordinates {
        status: SandboxStatus::Failed, has_runtime: false, has_operation: false, has_work_lease: false,
        failure_class: Some("provisioning_failed"), has_failed_provision: false, has_runtime_provision: false,
        has_home_recovery: false, has_checkpoint: false, has_recovery: false, recovery_attempted: false,
        suspended_generation: Some(4), high_water: 5,
    };
    let failed = legacy_recovery_coordinates(eligible);
    let at_water_mark = legacy_recovery_coordinates(LegacyRecoveryCoordinates { suspended_generation: Some(5), ..eligible });
    let already = legacy_recovery_coordinates(LegacyRecoveryCoordinates { recovery_attempted: true, ..eligible });
    assert(failed && !at_water_mark && !already); // checks legacy_recovery_coordinates_rule with custom_runtime_authority_client::check_legacy_recovery_coordinates in custom_runtime_authority_cases::the_legacy_recovery_candidate_keeps_the_exact_suspended_generation
}

}
