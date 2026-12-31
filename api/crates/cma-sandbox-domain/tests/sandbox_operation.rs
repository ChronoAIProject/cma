use cma_sandbox_domain::lease::MajorOpKind::*;
use cma_sandbox_domain::sandbox_operation::operation_owns_work;
use cma_sandbox_domain::status::SandboxStatus::*;

#[test]
fn only_current_lifecycle_keeps_the_matching_operation() {
    let statuses = [
        Provisioning,
        Active,
        Pausing,
        Paused,
        Reviving,
        Rotating,
        Retiring,
        Failed,
        Retired,
    ];
    let kinds = [
        ClaimPreparedSandbox,
        ProvisionSandbox,
        CreateWorkspace,
        RemoveWorkspace,
        StartAgent,
        Turn,
        StopAgent,
        RestartAgent,
        DeleteAgent,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ];
    let accepted = [
        (Provisioning, ClaimPreparedSandbox),
        (Provisioning, ProvisionSandbox),
        (Pausing, PauseSandbox),
        (Reviving, ReviveSandbox),
        (Rotating, UpdateSandboxImage),
        (Retiring, RetireSandbox),
    ];
    for status in statuses {
        for kind in kinds {
            assert_eq!(
                operation_owns_work(status, kind),
                accepted.contains(&(status, kind))
            );
        }
    }
}

#[test]
fn provider_plan_requires_object_size_and_native_quiescence() {
    use cma_sandbox_domain::sandbox_operation::{
        provider_plan_bytes, provider_plan_inputs, provider_plan_matches, provider_plan_object,
    };
    use cma_sandbox_domain::unpublished_recovery_records::SandboxUnpublishedRecoveryProof;

    assert!(!provider_plan_object(None));
    assert!(!provider_plan_object(Some(0)));
    assert!(provider_plan_object(Some(1)));
    assert!(provider_plan_bytes(&vec![0; 65536]));
    assert!(!provider_plan_bytes(&vec![0; 65537]));
    assert!(provider_plan_inputs(false, &1, "digest").is_none());
    assert_eq!(provider_plan_inputs(true, &1, "digest"), Some((&1, "digest")));
    assert!(provider_plan_matches("abc", "abc"));
    assert!(!provider_plan_matches("abc", "ABC"));

    assert!(SandboxUnpublishedRecoveryProof::provider_plan_digest(&serde_json::json!([])).is_err());
    assert!(SandboxUnpublishedRecoveryProof::provider_plan_digest(&serde_json::json!({})).is_err());
    let plan = |size| serde_json::json!({"x": "a".repeat(size)});
    assert!(SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan(65528)).is_ok());
    assert!(SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan(65529)).is_err());
}

#[test]
fn recovery_requires_the_exact_allocation_and_original_fence() {
    use cma_sandbox_domain::lease::ActiveOpLease;
    use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
    use cma_sandbox_domain::sandbox_operation::{observed_recovery_valid, reserved_recovery_valid};

    let previous = ActiveOpLease::successor(None, "revive".into(), ReviveSandbox, "worker".into(), 1).unwrap();
    let current = ActiveOpLease::successor(Some(&previous), "rotate".into(), UpdateSandboxImage, "worker".into(), 2).unwrap();
    let reservation = SandboxRuntimeProvisionReservation { operation_id: "revive".into(), generation: 4 };
    assert!(observed_recovery_valid::<u8, u8>(Some(4), None, None, true, &[], 3, 4, None));
    assert!(!observed_recovery_valid::<u8, u8>(Some(4), Some(&reservation), None, true, &[], 3, 4, None));
    assert!(!observed_recovery_valid::<u8, u8>(Some(3), None, None, true, &[], 3, 4, None));
    assert!(!observed_recovery_valid::<u8, u8>(Some(4), None, None, true, &[], 3, 5, None));
    let admitted = |prior, reservation, generation| reserved_recovery_valid::<u8, u8>(
        reservation, prior, Some(&current), None, true, &[], 3, generation, None,
    );
    assert!(admitted(Some(&previous), Some(&reservation), 4));
    assert!(!admitted(Some(&previous), None, 4));
    assert!(!admitted(None, Some(&reservation), 4));
    assert!(!admitted(Some(&previous), Some(&reservation), 5));
    let wrong = SandboxRuntimeProvisionReservation { operation_id: "other".into(), generation: 4 };
    assert!(!admitted(Some(&previous), Some(&wrong), 4));
}
