use super::*;
use layer2_core::sandbox::store::{
    SandboxReconciliationStore, SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
};

pub(super) async fn active_fixture() -> (Fixture, Sandbox, SystemTime) {
    let mut fixture = Fixture::new().await;
    let created = fixture.harness.create().await;
    let mut now = start_time(&created);
    let active = fixture
        .drive(
            &created.id,
            &mut now,
            SandboxStatus::Active,
            &runtime_image(),
        )
        .await;
    fixture.harness.adapter = fixture.adapter(&runtime_image());
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        fixture.harness.adapter.as_ref(),
        &active,
        "test",
    )
    .await
    .unwrap();
    (fixture, active, now)
}

pub(super) async fn reconcile(fixture: &Fixture, now: SystemTime) {
    SandboxReconciler::new(
        fixture.harness.store.clone(),
        fixture.adapter(&runtime_image()),
        Arc::new(fixture.harness.policy.clone()),
        "test".into(),
    )
    .initialize(now)
    .await
    .unwrap();
}

pub(super) async fn after_durable_boundary(sandbox: &Sandbox) -> SystemTime {
    let durable = stamp_time(&sandbox.updated_at);
    if let Ok(delay) = durable
        .duration_since(SystemTime::now())
        .map(|delay| delay + Duration::from_millis(10))
    {
        tokio::time::sleep(delay).await;
    }
    SystemTime::now()
}

#[path = "fair_recovery_tests.rs"]
mod fair_recovery_tests;

mod k1_mongo;

#[path = "binding_opportunity_tests.rs"]
mod binding_opportunity_tests;

#[path = "binding_authority_tests.rs"]
mod binding_authority_tests;
