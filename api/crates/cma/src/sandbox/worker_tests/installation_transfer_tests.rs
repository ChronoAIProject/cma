//! Exercise prepared installation proof across worker restart and runtime takeover.
use super::*;
use crate::sandbox::native_prepared::installation_digest;
use layer3_adapter::wire::v4::{
    CommandPlan, CredentialPlan, MutationProvenance, RotateCredentialPayload,
    RotateCredentialRequest, RuntimeIdentity,
};

async fn owned(harness: &Harness) -> (Arc<Pools>, Sandbox, String, SystemTime) {
    let pools = pools(harness, &[]);
    let prepared = ready(harness, &pools, reservation(harness).await).await;
    let mut sandbox = harness.stored(&prepared.id).await;
    let revision = sandbox.revision;
    sandbox.profile = prepared.plan.profile.clone();
    sandbox.runtime = prepared.runtime.clone();
    sandbox.lifecycle.home = prepared.home.clone();
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.work.execution = Some(prepared.plan.execution);
    sandbox.revision += 1;
    harness
        .store
        .save_sandbox(revision, sandbox.clone())
        .await
        .unwrap();
    let now = start_time(&sandbox) + Duration::from_secs(1);
    (
        pools,
        sandbox,
        prepared.installed_request_sha256.unwrap(),
        now,
    )
}

async fn claim(harness: &Harness, sandbox: &Sandbox, holder: &str, now: SystemTime) -> Sandbox {
    harness
        .store
        .claim_sandbox_work(
            &sandbox.id,
            holder,
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap()
}

fn rotate_request(sandbox: &Sandbox, action: &str) -> RotateCredentialRequest {
    let binding = sandbox.runtime.as_ref().unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let fence = 1;
    let rt_op_id = layer2_core::DeterministicKeyTree::new(sandbox.id.as_str(), action, fence)
        .supervisor_operation_key("rotate_credential")
        .to_string();
    RotateCredentialRequest::new_v4(
        fence,
        RotateCredentialPayload {
            rt_op_id,
            credential: CredentialPlan {
                value: layer3_adapter::RuntimeCredential::new("opaque-native-fixture"),
                custody_generation: Some(1),
                github_route: None,
            },
        },
        MutationProvenance {
            originating_fence: fence,
            runtime: RuntimeIdentity {
                sandbox_id: sandbox.id.to_string(),
                generation: binding.provision_generation.unwrap(),
                home_identity: home.identity().unwrap(),
                boot_id: binding.boot_id.clone().unwrap(),
            },
            workspace_id: None,
        },
    )
}

#[tokio::test]
async fn installation_transfer_survives_worker_restart_and_checks_again_before_delivery() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    harness.backend.record_credential_requests();
    let (pools, sandbox, digest, now) = owned(&harness).await;
    let original = sandbox.runtime.clone();
    let worker = harness.worker_with_adapter("transfer", adapter(&harness, pools.clone()));
    let claimed = claim(&harness, &sandbox, "transfer", now).await;
    let before = harness.backend.requests().await.len();
    assert!(worker
        .adopt_initial_runtime(claimed, Some(&digest), now)
        .await
        .unwrap()
        .is_none());
    let installed = harness.stored(&sandbox.id).await;
    assert_eq!(installed.status, SandboxStatus::Installing);
    assert_eq!(installed.work.step, SandboxWorkStep::MintInitialCredential);
    assert_eq!(installed.runtime, original);
    assert!(harness.actions.snapshot().is_empty());
    let requests = harness.backend.requests().await;
    assert_eq!(
        requests[before..]
            .iter()
            .filter(|(_, r)| matches!(r, RequestFrame::RuntimeStatus(_)))
            .count(),
        1
    );
    assert!(harness.backend.bootstrap_requests().is_empty());
    assert!(harness.backend.rotate_credential_requests().is_empty());
    let persisted: Sandbox =
        serde_json::from_slice(&serde_json::to_vec(&installed).unwrap()).unwrap();
    assert_eq!(persisted, installed);
    drop(worker);

    let restarted = adapter(&harness, pools);
    let handle = crate::sandbox::runtime_attachment::adopt_bound_runtime(
        restarted.as_ref(),
        &persisted,
        "test",
    )
    .await
    .unwrap();
    let request = rotate_request(&persisted, "fixture-adoption");
    let receipt = restarted
        .rotate_credential(&handle, &request)
        .await
        .unwrap();
    assert_eq!(receipt.authority_fence, request.authority_fence);
    assert_eq!(receipt.receipt.rt_op_id, request.request.rt_op_id);
    assert!(receipt.receipt.installed);
    assert!(
        harness
            .backend
            .snapshot(&handle)
            .await
            .unwrap()
            .credential_delivered
    );
    assert!(harness.backend.bootstrap_requests().is_empty());
    assert_eq!(harness.backend.rotate_credential_requests().len(), 1);
}

#[tokio::test]
async fn installation_transfer_refuses_a_mismatched_or_missing_digest() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, sandbox, digest, now) = owned(&harness).await;
    let execution = sandbox.work.execution.unwrap();
    let different_limits = installation_digest(&CommandPlan {
        commands: sandbox.profile.content.software_install_commands.clone(),
        timeout_seconds: execution.command_timeout_seconds + 1,
        total_timeout_seconds: execution.total_timeout_seconds,
        output_limit_bytes: layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
    });
    assert_ne!(different_limits, digest);
    let worker = harness.worker_with_adapter("transfer", adapter(&harness, pools));
    let claimed = claim(&harness, &sandbox, "transfer", now).await;
    let forged = "a".repeat(64);
    let before = harness.backend.requests().await;
    for proof in [Some(forged.as_str()), Some(different_limits.as_str()), None] {
        assert!(matches!(
            worker
                .adopt_initial_runtime(claimed.clone(), proof, now)
                .await,
            Err(SandboxStoreError::Conflict)
        ));
        assert_eq!(harness.stored(&sandbox.id).await, claimed);
    }
    assert_eq!(harness.backend.requests().await, before);
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_missing_runtime_reserves_replacement_before_any_credential() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, sandbox, digest, now) = owned(&harness).await;
    let runtime_adapter = adapter(&harness, pools);
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        runtime_adapter.as_ref(),
        &sandbox,
        "test",
    )
    .await
    .unwrap();
    let handle = RuntimeHandle::new(&sandbox.runtime.as_ref().unwrap().runtime_id);
    runtime_adapter.teardown(&handle).await.unwrap();
    let worker = harness.worker_with_adapter("transfer", runtime_adapter);
    let claimed = claim(&harness, &sandbox, "transfer", now).await;
    let replacement = worker
        .adopt_initial_runtime(claimed, Some(&digest), now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(harness.stored(&sandbox.id).await, replacement);
    assert_eq!(replacement.work.step, SandboxWorkStep::ProvisionRuntime);
    assert!(replacement.runtime.is_none());
    assert_eq!(replacement.lifecycle.runtime_generation_high_water, 2);
    assert_eq!(replacement.lifecycle.home, sandbox.lifecycle.home);
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_replaced_boot_waits_for_durable_recovery() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, sandbox, digest, now) = owned(&harness).await;
    let handle = RuntimeHandle::new(&sandbox.runtime.as_ref().unwrap().runtime_id);
    harness
        .backend
        .restart_persistent_process(&handle)
        .await
        .unwrap();
    let worker = harness.worker_with_adapter("transfer", adapter(&harness, pools));
    let claimed = claim(&harness, &sandbox, "transfer", now).await;
    worker
        .adopt_initial_runtime(claimed, Some(&digest), now)
        .await
        .unwrap();
    let retry = harness.stored(&sandbox.id).await;
    assert_eq!(retry.status, SandboxStatus::Provisioning);
    assert_eq!(retry.work.step, SandboxWorkStep::ProvisionRuntime);
    assert_eq!(retry.runtime, sandbox.runtime);
    assert!(retry.failure.is_none());
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_lost_inspection_is_retryable_without_minting() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, sandbox, digest, now) = owned(&harness).await;
    harness
        .backend
        .lose_next_response(WireOperation::RuntimeStatus);
    let worker = harness.worker_with_adapter("transfer", adapter(&harness, pools.clone()));
    let claimed = claim(&harness, &sandbox, "transfer", now).await;
    worker
        .adopt_initial_runtime(claimed, Some(&digest), now)
        .await
        .unwrap();
    let retry = harness.stored(&sandbox.id).await;
    assert_eq!(retry.work.step, SandboxWorkStep::ProvisionRuntime);
    assert!(harness.actions.snapshot().is_empty());
    let later = now + Duration::from_secs(10);
    let restarted = harness.worker_with_adapter("restarted", adapter(&harness, pools));
    let claimed = claim(&harness, &retry, "restarted", later).await;
    restarted
        .adopt_initial_runtime(claimed, Some(&digest), later)
        .await
        .unwrap();
    assert_eq!(
        harness.stored(&sandbox.id).await.work.step,
        SandboxWorkStep::MintInitialCredential
    );
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_stale_worker_cannot_publish_after_takeover() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, sandbox, digest, now) = owned(&harness).await;
    let worker = harness.worker_with_adapter("stale", adapter(&harness, pools));
    let stale = claim(&harness, &sandbox, "stale", now).await;
    let current = claim(
        &harness,
        &sandbox,
        "takeover",
        now + Duration::from_secs(61),
    )
    .await;
    assert!(matches!(
        worker
            .adopt_initial_runtime(stale, Some(&digest), now)
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(harness.stored(&sandbox.id).await, current);
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_does_not_bypass_delivery_boot_check() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, sandbox, digest, now) = owned(&harness).await;
    let runtime_adapter = adapter(&harness, pools);
    let worker = harness.worker_with_adapter("transfer", runtime_adapter.clone());
    let claimed = claim(&harness, &sandbox, "transfer", now).await;
    worker
        .adopt_initial_runtime(claimed, Some(&digest), now)
        .await
        .unwrap();
    let installed = harness.stored(&sandbox.id).await;
    let handle = RuntimeHandle::new(&sandbox.runtime.as_ref().unwrap().runtime_id);
    harness
        .backend
        .restart_persistent_process(&handle)
        .await
        .unwrap();
    assert!(runtime_adapter
        .rotate_credential(&handle, &rotate_request(&installed, "stale-boot"))
        .await
        .is_err());
    assert_eq!(harness.stored(&sandbox.id).await, installed);
    assert!(!installed.credential.delivered);
    assert!(
        !harness
            .backend
            .snapshot(&handle)
            .await
            .unwrap()
            .credential_delivered
    );
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_refuses_unexpected_runtime_credential() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, sandbox, digest, now) = owned(&harness).await;
    let runtime_adapter = adapter(&harness, pools);
    let handle = RuntimeHandle::new(&sandbox.runtime.as_ref().unwrap().runtime_id);
    let worker = harness.worker_with_adapter("transfer", runtime_adapter.clone());
    // Attach this fresh replica before deliberately contaminating the fixture.
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        runtime_adapter.as_ref(),
        &sandbox,
        "test",
    )
    .await
    .unwrap();
    runtime_adapter
        .rotate_credential(&handle, &rotate_request(&sandbox, "fixture-contamination"))
        .await
        .unwrap();
    let claimed = claim(&harness, &sandbox, "transfer", now).await;
    worker
        .adopt_initial_runtime(claimed, Some(&digest), now)
        .await
        .unwrap();
    assert_eq!(
        harness.stored(&sandbox.id).await.status,
        SandboxStatus::Failed
    );
    assert!(harness.actions.snapshot().is_empty());
}
