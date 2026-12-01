use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    SandboxCredentialAuthority, SandboxUnpublishedRecoveryProof,
    SandboxUnpublishedRecoverySnapshot, SandboxUnpublishedRecoveryVerifier,
};

struct NeverVerify;

#[async_trait::async_trait]
impl SandboxUnpublishedRecoveryVerifier for NeverVerify {
    async fn verify(
        &self,
        _: &SandboxUnpublishedRecoverySnapshot,
    ) -> Result<SandboxUnpublishedRecoveryProof, SandboxStoreError> {
        panic!("reading runtime guidance must not verify or admit a recovery")
    }
}

fn failed_manual_update(successor_bound: bool) -> Sandbox {
    let mut sandbox = stored_sandbox("sbx_update", "owner", SandboxStatus::Active, 4);
    sandbox.runtime = Some(RuntimeBinding {
        runtime_id: "agent-sandbox:member:sandbox-uid".into(),
        runtime_version: "runtime-v1".into(),
        provision_generation: Some(1),
        boot_id: Some("b".repeat(32)),
        bound_at: NOW.into(),
    });
    sandbox.lifecycle.home = Some(Box::new(retained::reopen::home(&sandbox.id)));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.credential.key_generation = 1;
    sandbox.credential.delivered = true;
    sandbox.credential.current = Some(SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "fixture-credential-reference".into(),
        provider_state_version: 1,
        issued_at: NOW.into(),
        expires_at: "2026-09-06T00:00:00Z".into(),
        grant_fingerprint: "b".repeat(64),
    });
    assert!(sandbox
        .request_runtime_update("runtime-v2".into(), false, NOW.into())
        .unwrap());
    let at_ms = i64::try_from(layer2_core::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    let lease = ActiveOpLease::successor(
        sandbox.operation_lease(),
        "manual-image-update".into(),
        MajorOpKind::UpdateSandboxImage,
        "fixture-worker".into(),
        at_ms,
    )
    .unwrap();
    sandbox
        .begin_image_rotation("runtime-v2".into(), NOW.into(), lease.clone())
        .unwrap();
    if successor_bound {
        let successor = sandbox.runtime.as_mut().unwrap();
        successor.runtime_version = "runtime-v2".into();
        successor.provision_generation = Some(2);
        successor.boot_id = Some("c".repeat(32));
        sandbox.lifecycle.runtime_generation_high_water = 2;
    }
    sandbox
        .park_failed_runtime_update(
            TypedFailure {
                class: "terminal_validation".into(),
                detail: "Synthetic provider refusal".into(),
            },
            &lease,
            NOW.into(),
        )
        .unwrap();
    let rollback = sandbox.in_flight_operation().unwrap();
    assert_eq!(rollback.phase, OpExecPhase::FencingRollback);
    assert_eq!(rollback.op_id, lease.op_id);
    assert_eq!(rollback.op_fence, lease.op_fence);
    assert_eq!(rollback.deadline_at_ms, lease.deadline_at_ms);
    if successor_bound {
        // This retained failure was observed after the admitted replacement boot.
        sandbox.work.attempts = 1;
    }
    sandbox.revision = 1;
    sandbox.validate().unwrap();
    sandbox
}

#[tokio::test]
async fn parked_update_exposes_the_exact_retry_target_and_keeps_the_pinned_request() {
    for (successor_bound, recovery, expected) in [
        (true, true, Some("runtime-v3")),
        (false, true, Some("runtime-v2")),
        (true, false, None),
    ] {
        let mut f = fixture(3);
        let sandbox = failed_manual_update(successor_bound);
        assert_eq!(sandbox.unpublished_recovery_candidate(), successor_bound);
        f.store.create_sandbox(sandbox.clone()).await.unwrap();
        let mut service = SandboxRuntimeUpdateService::new(f.store.clone(), "runtime-v3".into());
        if recovery {
            service = service.with_unpublished_recovery(Arc::new(NeverVerify));
        }
        f.state = f.state.with_runtime_updates(Arc::new(service));
        let router = hierarchy_router(f.state);
        let (status, body) = json_response(
            &router,
            authenticated(Method::GET, "/api/v1/sandboxes/sbx_update", None, None),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "rotating");
        let update = &body["runtime_update"];
        assert_eq!(update["state"], "failed");
        assert_eq!(update["can_update"], recovery);
        assert_eq!(update["target_version"], "runtime-v2");
        assert_eq!(update["latest_version"], "runtime-v3");
        assert_eq!(update["preserves_home"], true);
        assert_eq!(update["failure"]["code"], "terminal_validation");
        let message = update["failure"]["message"].as_str().unwrap();
        assert!(message.starts_with("The runtime update stopped at its current step."));
        assert_eq!(update["retry_target_version"].as_str(), expected);
        assert_eq!(message.contains("Retry the runtime update"), recovery);
        assert!(!message.contains("Synthetic provider refusal"));
        if expected == Some("runtime-v3") {
            let (status, problem) = json_response(
                &router,
                authenticated(
                    Method::POST,
                    PATH,
                    Some(json!({"target_version": "runtime-v2"})),
                    Some("stale-retry"),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(problem["code"], "runtime_update_target_changed");
        }
        assert_eq!(
            f.store.get_sandbox(&sandbox.id).await.unwrap(),
            Some(sandbox)
        );
    }
}
