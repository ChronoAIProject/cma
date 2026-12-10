use super::test_support::*;
use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::lifecycle_test_support::NOW;
use crate::sandbox::lifecycle_tests::lease;
use crate::sandbox::*;
use std::time::{Duration, UNIX_EPOCH};

const RECOVERY_AT: &str = "2026-09-05T00:32:01Z";

#[test]
fn custom_runtime_unpublished_recovery_preserves_admitted_pin_and_explicit_request() {
    let mut value = custom();
    queue(&mut value, 'b', "migration-1");
    admit(&mut value, 'b');
    suspend(&mut value);
    provision(&mut value, 'b');
    let update = value.in_flight_operation().unwrap().clone();
    value
        .park_failed_runtime_update(
            TypedFailure {
                class: "runtime_update_failed".into(),
                detail: "reopen failed".into(),
            },
            &update,
            NOW.into(),
        )
        .unwrap();
    // Observe the failed reopen after the retry counter has been persisted.
    value.work.attempts = 1;
    assert!(value.unpublished_recovery_candidate());
    let original = value.clone();
    let snapshot = SandboxUnpublishedRecoverySnapshot {
        sandbox: value,
        agents: vec![],
        workspaces: vec![],
    };
    snapshot.validate().unwrap();
    let binding = snapshot.sandbox.retained_runtime_binding().unwrap();
    let plan = serde_json::json!({"inspection":"fixture"});
    let request = SandboxUnpublishedRecoveryRequest {
        proof: SandboxUnpublishedRecoveryProof {
            sandbox_id: snapshot.sandbox.id.clone(),
            runtime_id: binding.runtime_id.clone(),
            runtime_generation: binding.provision_generation.unwrap(),
            reserved_provision: None,
            observed_provision_generation: None,
            home_identity: snapshot.home_identity().unwrap(),
            boot_id: binding.boot_id.clone(),
            runtime_process_absent: true,
            requires_native_quiescence: true,
            provider_plan_sha256: SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan)
                .unwrap(),
            provider_plan: plan,
            conversations: vec![],
        },
        snapshot: snapshot.clone(),
        target_runtime_version: image('b'),
        released_runtime: None,
        automatic: true,
        requested_at: RECOVERY_AT.into(),
    };
    let admitted = lease(
        snapshot.sandbox.operation_lease(),
        "custom-recovery",
        MajorOpKind::UpdateSandboxImage,
        RECOVERY_AT,
    );
    let mut recovered = apply_unpublished_runtime_recovery(&snapshot, &request, admitted.clone())
        .unwrap()
        .sandbox;
    assert_eq!(recovered.in_flight_operation(), Some(&admitted));
    assert_eq!(
        recovered.effective_custom_runtime_image(),
        Some(image('a').as_str())
    );
    assert_eq!(
        recovered.custom_runtime_image_for_binding().unwrap(),
        Some(image('b').as_str())
    );
    assert_eq!(
        recovered.lifecycle.custom_runtime,
        original.lifecycle.custom_runtime
    );
    assert_eq!(
        recovered.runtime_update_request().unwrap().requested_at,
        original.runtime_update_request().unwrap().requested_at
    );
    assert!(!recovered.runtime_update_request().unwrap().automatic);
    assert_eq!(
        recovered.runtime_update_request().unwrap().started_at,
        original.runtime_update_request().unwrap().started_at
    );
    let recovery = recovered.in_flight_operation().unwrap().clone();
    recovered
        .park_failed_runtime_update(
            TypedFailure {
                class: "runtime_update_failed".into(),
                detail: "fixture".into(),
            },
            &recovery,
            RECOVERY_AT.into(),
        )
        .unwrap();
    let started = crate::seconds_from_rfc3339(RECOVERY_AT).unwrap();
    for elapsed in [0, 89, 90, 100] {
        let observed = SandboxLifecycleResult::observe(
            &recovered,
            None,
            UNIX_EPOCH + Duration::from_secs(started + elapsed),
            false,
        )
        .unwrap();
        let overdue = elapsed >= LIFECYCLE_RESULT_SECONDS;
        let expected = if overdue {
            SandboxLifecycleResultState::RecoverablePending
        } else {
            SandboxLifecycleResultState::InProgress
        };
        assert_eq!(observed.state, expected);
        assert_eq!(observed.code, overdue.then_some("runtime_update_stalled"));
        assert_eq!(
            observed.operation_id.as_deref(),
            Some(recovery.op_id.as_str())
        );
        assert_eq!(observed.started_at.as_deref(), Some(RECOVERY_AT));
        assert!(observed.continuing);
        assert_eq!(observed.retry_after_seconds, Some(5));
    }
    let mut mismatched = recovered.clone();
    mismatched
        .lifecycle
        .unpublished_recovery
        .as_mut()
        .unwrap()
        .operation_id = "different-operation".into();
    let overdue = UNIX_EPOCH + Duration::from_secs(started + 100);
    let observed = SandboxLifecycleResult::observe(&mismatched, None, overdue, false).unwrap();
    assert_eq!(
        observed.state,
        SandboxLifecycleResultState::RecoverablePending
    );
    assert_eq!(observed.retry_after_seconds, Some(5));
    let mut wrong = request;
    wrong.automatic = false;
    wrong.target_runtime_version = image('c');
    assert!(apply_unpublished_runtime_recovery(&snapshot, &wrong, admitted).is_err());
}

#[test]
fn custom_runtime_unpublished_recovery_does_not_authorize_first_custom_migration() {
    let mut value = custom();
    value.status = SandboxStatus::Failed;
    value.failure = Some(TypedFailure {
        class: "restore_failed".into(),
        detail: "fixture".into(),
    });
    assert!(!value.supports_retained_custom_runtime_recovery());
    assert!(!value.unpublished_recovery_candidate());
}
