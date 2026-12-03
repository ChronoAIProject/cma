use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use mongodb::bson::{doc, Document};

async fn active_native() -> (FencedNativeFixture, Sandbox) {
    let fixture = FencedNativeFixture::new().await;
    let created = fixture.create().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    (fixture, active)
}

async fn observe_loss(fixture: &FencedNativeFixture, active: &Sandbox) -> Sandbox {
    let now = after_durable_boundary(active).await;
    SandboxReconciler::new(
        fixture.store.clone(),
        fixture.adapter(&runtime_image()),
        Arc::new(fixture.policy()),
        "test".into(),
    )
    .initialize(now)
    .await
    .unwrap();
    let recovering = fixture.stored(&active.id).await;
    assert_eq!(recovering.status, SandboxStatus::Reviving);
    assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        recovering.retained_runtime_binding(),
        active.runtime.as_ref()
    );
    assert!(recovering.runtime.is_none());
    recovering
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stale_loss_observation_and_worker_cannot_suspend_a_newer_recovery() {
    let (fixture, active) = active_native().await;
    fixture.backend().restart_process().await;
    let observed_at = rfc3339_at(after_durable_boundary(&active).await);
    let stale_observation = SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_runtime: active.runtime.clone(),
        native_retirement_finality: false,
        retain_runtime: true,
        interruption_cause: Default::default(),
        observed_at,
    };
    let recovering = observe_loss(&fixture, &active).await;
    let store = &fixture.store;
    let phases = store.sandbox_phases("reviving");
    let rows = fixture.database().collection::<Document>("sandboxes");
    let identity = doc! { "_id": active.id.as_str() };
    let original = recovering.in_flight_operation().unwrap();
    let expiry = phases.server_time_ms().await.unwrap() - 1;
    let expired = rows
        .update_one(
            doc! {
                "_id": active.id.as_str(),
                "op_lease.op_id": &original.op_id,
                "op_lease.op_fence": i64::try_from(original.op_fence).unwrap(),
            },
            doc! { "$set": { "op_lease.lease_until_ms": expiry } },
        )
        .await
        .unwrap();
    assert_eq!(expired.modified_count, 1);
    let stale = fixture.context(&active.id).await;
    assert_eq!(stale.lease.op_id, original.op_id);
    assert_eq!(stale.lease.op_fence, original.op_fence);
    assert_eq!(stale.lease.lease_until_ms, expiry);
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&stale, "fixture-recovery-successor", stale.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the successor must claim the expired recovery");
    };
    assert_eq!(successor.lease.op_id, stale.lease.op_id);
    assert_eq!(successor.lease.op_fence, stale.lease.op_fence + 1);
    let current = rows.find_one(identity.clone()).await.unwrap().unwrap();
    let request = fixture.backend().request().await;
    let calls = fixture.backend().calls.snapshot();
    assert_eq!(
        store.recover_runtime_loss(stale_observation).await.unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    assert_eq!(
        phases
            .renew_operation_lease(&stale, phases.server_time_ms().await.unwrap())
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    let worker = fixture.worker_for(&runtime_image(), &stale.lease.owner_member);
    assert!(worker
        .prove_stopped_without_revive_launch(store, &stale)
        .await
        .unwrap()
        .is_none());
    assert_eq!(rows.find_one(identity).await.unwrap(), Some(current));
    assert_eq!(fixture.backend().request().await, request);
    assert_eq!(fixture.backend().calls.snapshot(), calls);
    fixture.finish().await;
}
