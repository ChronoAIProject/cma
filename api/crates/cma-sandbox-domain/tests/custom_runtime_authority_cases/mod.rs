use cma_sandbox_domain::custom_runtime_authority::*;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn the_legacy_recovery_candidate_keeps_the_exact_suspended_generation() {
    let failed = || LegacyRecoveryCoordinates {
        status: SandboxStatus::Failed,
        has_runtime: false,
        has_operation: false,
        has_work_lease: false,
        failure_class: Some("provisioning_failed"),
        has_failed_provision: false,
        has_runtime_provision: false,
        has_home_recovery: false,
        has_checkpoint: false,
        has_recovery: false,
        recovery_attempted: false,
        suspended_generation: Some(4),
        high_water: 5,
    };
    assert!(legacy_recovery_coordinates(failed()));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        suspended_generation: Some(5),
        ..failed()
    }));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        suspended_generation: Some(0),
        ..failed()
    }));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        has_operation: true,
        ..failed()
    }));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        recovery_attempted: true,
        ..failed()
    }));
    assert!(!legacy_recovery_coordinates(LegacyRecoveryCoordinates {
        failure_class: Some("provider_lost"),
        ..failed()
    }));
}
