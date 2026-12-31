use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource, PhaseBError};
use cma_sandbox_domain::{lease::ActiveOpLease, status::SandboxStatus};
use cma_sandbox_ops::worker::lifecycle::unpublished_recovery_numbered_rules::*;

fn lease(origin: Option<u64>, expiry: i64) -> ActiveOpLease {
    serde_json::from_value(serde_json::json!({
        "op_id": "image-update",
        "op_kind": "update_sandbox_image",
        "op_fence": 7,
        "admitted_fence": origin,
        "owner_member": "member",
        "lease_until_ms": expiry,
        "deadline_at_ms": 500,
        "phase": "executing"
    }))
    .unwrap()
}

#[test]
fn numbered_quiescence_claim_rule() {
    let expected = lease(None, 100);
    let admitted = |resource, sandbox, status, observed| {
        numbered_quiescence_claim(resource, sandbox, "sbx", status, observed, &expected)
    };
    let sandbox = OperationResource::Sandbox;
    let rotating = SandboxStatus::Rotating;
    assert!(admitted(&sandbox, "sbx", rotating, Some(&expected)));
    assert!(!admitted(&sandbox, "other", rotating, Some(&expected)));
    assert!(!admitted(
        &sandbox,
        "sbx",
        SandboxStatus::Active,
        Some(&expected)
    ));
    assert!(!admitted(&sandbox, "sbx", rotating, None));
    let extended = lease(None, 101);
    let explicit_origin = lease(Some(7), 100);
    assert!(!admitted(&sandbox, "sbx", rotating, Some(&extended)));
    assert!(!admitted(&sandbox, "sbx", rotating, Some(&explicit_origin)));
    let workspace = OperationResource::Workspace("wsp".into());
    assert!(!admitted(&workspace, "sbx", rotating, Some(&expected)));
}

#[test]
fn numbered_quiescence_confirmation_rule() {
    for confirmed in [Confirmed::Applied(()), Confirmed::Replayed(())] {
        assert_eq!(numbered_quiescence_confirmation(Ok(confirmed), 17), Ok(()));
    }
    for refused in [Confirmed::StaleFence, Confirmed::Superseded] {
        assert_eq!(numbered_quiescence_confirmation(Ok(refused), 17), Err(17));
    }
    assert_eq!(numbered_quiescence_confirmation(Err(42), 17), Err(42));
}

#[test]
fn numbered_quiescence_recovery_rule() {
    assert_eq!(
        numbered_quiescence_recovery("op", Some(("op", &7, false))),
        Some((&7, false))
    );
    assert_eq!(
        numbered_quiescence_recovery("op", Some(("op", &7, true))),
        Some((&7, true))
    );
    assert_eq!(
        numbered_quiescence_recovery("op", Some(("other", &7, true))),
        None
    );
    assert_eq!(numbered_quiescence_recovery::<u64>("op", None), None);
}

#[test]
fn numbered_quiescence_failure_rule() {
    assert_eq!(
        numbered_quiescence_failure(QuiescenceStoreFailure::Conflict),
        QuiescenceFailureRoute::CustodyLost
    );
    assert_eq!(
        numbered_quiescence_failure(QuiescenceStoreFailure::Corrupt),
        QuiescenceFailureRoute::ExternalAction
    );
    assert_eq!(
        numbered_quiescence_failure(QuiescenceStoreFailure::Other),
        QuiescenceFailureRoute::Transient
    );
}

#[test]
fn numbered_quiescence_retry_rule() {
    assert_eq!(
        numbered_quiescence_retry::<_, ()>(false, 8),
        PhaseBError::RetryAfter(8)
    );
    assert_eq!(
        numbered_quiescence_retry::<_, ()>(true, 9),
        PhaseBError::Fatal
    );
}

#[test]
fn quiescence_retry_budget_preserves_conflict_external_and_transient_outcomes() {
    use cma_sandbox_ops::worker::lifecycle::unpublished_recovery_numbered::{
        quiescence_failure, quiescence_failure_kind,
    };
    use layer2_core::sandbox::work_retry::WorkRetryFailure;
    use layer2_core::sandbox::SandboxStoreError;
    use std::time::Duration;

    let base = Duration::from_secs(1);
    assert_eq!(
        quiescence_failure(SandboxStoreError::Conflict, 0, base),
        PhaseBError::CustodyLost
    );
    let corrupt = SandboxStoreError::Corrupt("fixture".into());
    assert_eq!(
        quiescence_failure(corrupt.clone(), 2, base),
        PhaseBError::RetryAfter(Duration::from_secs(4))
    );
    assert_eq!(quiescence_failure(corrupt, 3, base), PhaseBError::Fatal);
    assert_eq!(quiescence_failure_kind(&SandboxStoreError::Conflict), None);
    for error in super::retained_control::sandbox_store_errors_except_conflict() {
        if matches!(error, SandboxStoreError::Corrupt(_)) {
            assert_eq!(
                quiescence_failure_kind(&error),
                Some(WorkRetryFailure::ExternalAction)
            );
        } else {
            assert_eq!(
                quiescence_failure_kind(&error),
                Some(WorkRetryFailure::Transient),
                "{error:?}"
            );
            assert_eq!(
                quiescence_failure(error.clone(), 11, base),
                PhaseBError::RetryAfter(Duration::from_secs(16))
            );
            assert_eq!(quiescence_failure(error, 12, base), PhaseBError::Fatal);
        }
    }
}

#[tokio::test]
async fn quiescence_rechecks_claim_before_reporting_provider_error() {
    use cma_operation_runner::fenced_timeout::{OperationContext, QuiescenceTarget};
    use cma_sandbox_ops::worker::lifecycle::unpublished_recovery_numbered::quiesce_unpublished_runtime;
    use layer2_core::sandbox::{
        SandboxHomeRecovery, SandboxRotationIdentity, SandboxStoreError,
        SandboxUnpublishedRecoveryProof, SandboxUnpublishedRecoveryState,
    };
    use std::{
        sync::Mutex,
        time::{Duration, SystemTime},
    };

    let (mut sandbox, process) = super::runtime_authority_fixture();
    let lease = lease(None, 100);
    sandbox.status = SandboxStatus::Rotating;
    sandbox.hydrate_operation_lease(Some(lease.clone()));
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: process.home_identity.clone(),
        source_generation: 1,
        resume_pause: None,
    }));
    let plan = serde_json::json!({"fixture": true});
    let recovery = SandboxUnpublishedRecoveryState {
        operation_id: lease.op_id.clone(),
        admitted_at: "2026-09-05T00:00:00Z".into(),
        identity: SandboxRotationIdentity::capture(&sandbox, &[]).unwrap(),
        reserved_predecessor: None,
        proof: Box::new(SandboxUnpublishedRecoveryProof {
            sandbox_id: sandbox.id.clone(),
            runtime_id: "runtime-old".into(),
            runtime_generation: 1,
            reserved_provision: None,
            observed_provision_generation: None,
            home_identity: process.home_identity.clone(),
            boot_id: Some(process.boot_id.clone()),
            runtime_process_absent: false,
            requires_native_quiescence: true,
            provider_plan_sha256: SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan)
                .unwrap(),
            provider_plan: plan,
            conversations: vec![],
        }),
        quiescence: None,
    };
    recovery.validate_for(&sandbox).unwrap();
    sandbox.lifecycle.unpublished_recovery = Some(Box::new(recovery));
    let ctx = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 2,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime-old".into(),
            boot_id: process.boot_id,
            home_identity: process.home_identity,
        },
    };
    let record = Mutex::new(Vec::new());
    let result = quiesce_unpublished_runtime(
        &ctx,
        &sandbox,
        SystemTime::UNIX_EPOCH,
        Duration::from_secs(1),
        || async {
            let mut events = record.lock().unwrap();
            let confirmation = if events.is_empty() {
                Confirmed::Replayed(())
            } else {
                Confirmed::StaleFence
            };
            events.push("claim");
            Ok(confirmation)
        },
        async {
            record.lock().unwrap().push("provider");
            Err(SandboxStoreError::Corrupt("provider refusal".into()))
        },
        |_| async {
            record.lock().unwrap().push("commit");
            Ok(())
        },
    )
    .await;
    assert_eq!(result, Err(PhaseBError::CustodyLost));
    assert_eq!(record.into_inner().unwrap(), ["claim", "provider", "claim"]);
}
