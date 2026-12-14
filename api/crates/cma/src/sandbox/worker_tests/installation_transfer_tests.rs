//! Recheck retained preparation before transferring it to an owned create.
use super::*;
use crate::sandbox::native_prepared::prepared_create_request;
use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceTarget,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::CredentialPlan;

async fn prepared(harness: &Harness) -> (Arc<Pools>, WarmSandbox) {
    let pools = pools(harness, &[]);
    let record = ready(harness, &pools, reservation(harness).await).await;
    (pools, record)
}

async fn verify(
    harness: &Harness,
    pools: &Arc<Pools>,
    record: &WarmSandbox,
) -> layer3_adapter::Result<WarmSandbox> {
    prepare_step(
        adapter(harness, pools.clone()).as_ref(),
        "test",
        record,
        &prepared_home_policy(),
    )
    .await
}

async fn claim(
    harness: &Harness,
    mut record: WarmSandbox,
) -> (Sandbox, WarmSandbox, OperationContext) {
    let mut parent = harness.stored(&record.id).await;
    parent.profile = record.plan.profile.clone();
    parent.runtime = record.runtime.clone();
    parent.lifecycle.home = record.home.clone();
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.work.execution = Some(record.plan.execution);
    parent.work.prepared_installation_digest = record.installed_request_sha256.clone();
    record.state = WarmSandboxState::Claimed;
    let ctx = OperationContext {
        sandbox_id: parent.id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-claim".into(),
            MajorOpKind::ClaimPreparedSandbox,
            "original".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(parent.id.as_str()),
            claim: None,
            controller: None,
        },
    };
    (parent, record, ctx)
}

fn credential() -> CredentialPlan {
    CredentialPlan {
        github_public_only: false,
        value: layer3_adapter::RuntimeCredential::new("synthetic-credential"),
        custody_generation: Some(1),
        github_route: None,
    }
}

#[tokio::test]
async fn installation_transfer_survives_worker_restart_and_checks_again_before_delivery() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, retained) = prepared(&harness).await;
    let saved: WarmSandbox =
        serde_json::from_slice(&serde_json::to_vec(&retained).unwrap()).unwrap();
    assert_eq!(saved, retained);
    let before = harness.backend.requests().await.len();
    let checked = verify(&harness, &pools, &saved).await.unwrap();
    assert_eq!(checked.state, WarmSandboxState::Ready);
    assert_eq!(checked.runtime, retained.runtime);
    assert_eq!(
        checked.installed_request_sha256,
        retained.installed_request_sha256
    );
    assert_eq!(
        harness.backend.requests().await[before..]
            .iter()
            .filter(|(_, request)| matches!(request, RequestFrame::RuntimeStatus(_)))
            .count(),
        1
    );
    let (parent, reservation, ctx) = claim(&harness, checked).await;
    let request = prepared_create_request(&parent, &reservation, &ctx, credential()).unwrap();
    assert_eq!(request.request.credential.custody_generation, Some(1));
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_refuses_mismatched_or_missing_installation_digest() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (_, retained) = prepared(&harness).await;
    let (mut parent, reservation, ctx) = claim(&harness, retained).await;
    for digest in [None, Some("d".repeat(64))] {
        parent.work.prepared_installation_digest = digest;
        assert!(prepared_create_request(&parent, &reservation, &ctx, credential()).is_err());
    }
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_missing_runtime_cannot_receive_credentials() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, retained) = prepared(&harness).await;
    let runtime_adapter = adapter(&harness, pools.clone());
    let (parent, _, _) = claim(&harness, retained.clone()).await;
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        runtime_adapter.as_ref(),
        &parent,
        "test",
    )
    .await
    .unwrap();
    let handle = RuntimeHandle::new(&retained.runtime.as_ref().unwrap().runtime_id);
    runtime_adapter.teardown(&handle).await.unwrap();
    assert_eq!(
        verify(&harness, &pools, &retained).await.unwrap().state,
        WarmSandboxState::Retiring
    );
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_replaced_boot_waits_for_durable_recovery() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, retained) = prepared(&harness).await;
    let handle = RuntimeHandle::new(&retained.runtime.as_ref().unwrap().runtime_id);
    harness
        .backend
        .restart_persistent_process(&handle)
        .await
        .unwrap();
    let retry = verify(&harness, &pools, &retained).await.unwrap();
    assert_eq!(retry.state, WarmSandboxState::Retiring);
    assert_eq!(retry.runtime, retained.runtime);
    assert_eq!(retry.home, retained.home);
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test(start_paused = true)]
async fn installation_transfer_lost_inspection_is_retryable_without_minting() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (pools, retained) = prepared(&harness).await;
    harness
        .backend
        .lose_next_response(WireOperation::RuntimeStatus);
    let started = tokio::time::Instant::now();
    let verified = verify(&harness, &pools, &retained).await.unwrap();
    assert_eq!(started.elapsed(), Duration::from_secs(5));
    assert_eq!(verified.state, WarmSandboxState::Ready);
    assert_eq!(verified.runtime, retained.runtime);
    assert_eq!(
        verified.installed_request_sha256,
        retained.installed_request_sha256
    );
    assert!(harness.actions.snapshot().is_empty());
}

#[tokio::test]
async fn installation_transfer_does_not_bypass_delivery_boot_check() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let (_, retained) = prepared(&harness).await;
    let (mut parent, reservation, ctx) = claim(&harness, retained).await;
    let original = prepared_create_request(&parent, &reservation, &ctx, credential()).unwrap();
    parent.runtime.as_mut().unwrap().boot_id = Some("e".repeat(32));
    assert!(prepared_create_request(&parent, &reservation, &ctx, credential()).is_err());
    assert_eq!(original.authority_fence, 1);
    assert!(harness.actions.snapshot().is_empty());
}
