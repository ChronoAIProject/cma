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

#[tokio::test]
async fn process_loss_retains_object_home_and_conversations_across_every_worker_restart() {
    let mut fixture = Fixture::new().await;
    let original_image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    let created = fixture.harness.create().await;
    let mut now = start_time(&created);
    let active = fixture
        .drive(
            &created.id,
            &mut now,
            SandboxStatus::Active,
            &original_image,
        )
        .await;
    fixture.harness.adapter = fixture.adapter(&original_image);
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        fixture.harness.adapter.as_ref(),
        &active,
        "test",
    )
    .await
    .unwrap();
    let agent = lifecycle_recovery_tests::prepare_agent(&fixture.harness, &active, now, 1).await;
    let original = fixture.backend.snapshot().await;
    fixture.backend.restart_process().await;
    now = after_durable_boundary(&active).await;
    reconcile(&fixture, now).await;
    let recovering = fixture.harness.stored(&active.id).await;
    assert_eq!(recovering.status, SandboxStatus::Reviving);
    assert!(recovering.runtime.is_none());
    assert_eq!(
        recovering.lifecycle.suspended_runtime.as_deref(),
        active.runtime.as_ref()
    );
    assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
    let interruption = recovering.lifecycle.interruption.as_ref().unwrap();
    assert_eq!(
        interruption.cause,
        layer2_core::sandbox::SandboxInterruptionCause::RuntimeUnavailable
    );
    assert_eq!(interruption.detected_at, rfc3339_at(now));
    assert_eq!(
        interruption.memory_limit_mib,
        active.profile.content.memory_mib
    );
    let persisted = serde_json::to_vec(&recovering).unwrap();
    assert_eq!(
        serde_json::from_slice::<Sandbox>(&persisted).unwrap(),
        recovering
    );

    fixture.backend.lose_suspend.store(true, Ordering::SeqCst);
    fixture.backend.lose_resume.store(true, Ordering::SeqCst);
    let newer_image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let resumed = fixture
        .drive(&active.id, &mut now, SandboxStatus::Active, &newer_image)
        .await;
    let before = active.runtime.as_ref().unwrap();
    let after = resumed.runtime.as_ref().unwrap();
    assert_eq!(after.runtime_id, before.runtime_id);
    assert_eq!(after.runtime_version, before.runtime_version);
    assert!(after.provision_generation > before.provision_generation);
    assert_ne!(after.boot_id, before.boot_id);
    assert_eq!(resumed.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        resumed.lifecycle.interruption,
        recovering.lifecycle.interruption
    );
    assert!(resumed.lifecycle.suspended_runtime.is_none());
    let snapshot = fixture.backend.snapshot().await;
    assert_eq!(snapshot.workspaces, original.workspaces);
    assert_eq!(snapshot.worktrees, original.worktrees);
    assert_eq!(snapshot.homes, original.homes);
    let restored = fixture
        .harness
        .store
        .get_agent(&agent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        restored.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(restored.status, AgentStatus::Ready);
    let calls = fixture.backend.calls.snapshot();
    for operation in ["create", "suspend", "resume"] {
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.as_str() == operation)
                .count(),
            1,
            "{calls:?}"
        );
    }
    assert!(calls.contains(&"resume-replay".into()));
    assert!(!calls.contains(&"delete-retained".into()));
    // NativeBackend::reclaim panics: recovery may not delete the original CRD.
}

fn loss_of(active: &Sandbox) -> SandboxRuntimeLossRequest {
    SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_runtime: active.runtime.clone(),
        native_retirement_finality: false,
        retain_runtime: true,
        interruption_cause: Default::default(),
        observed_at: layer2_core::now_rfc3339(),
    }
}

#[tokio::test]
async fn older_recovery_without_retained_binding_fails_without_reclaiming_original_home() {
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::SandboxStore;
    use mongodb::bson::doc;

    let store = InMemorySandboxStore::default();
    let active = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(active.clone()).await.unwrap();
    assert_eq!(
        store.recover_runtime_loss(loss_of(&active)).await.unwrap(),
        SandboxRuntimeLossOutcome::RecoveryScheduled,
    );
    let recovering = store.get_sandbox(&active.id).await.unwrap().unwrap();
    let source = active.runtime.as_ref().unwrap();
    let row = doc! {"runtime_image": &source.runtime_version};
    assert_eq!(
        MongoSandboxStore::fixture_verified_revive_source(&recovering, &row),
        Ok(source)
    );
    let mut historical = recovering.clone();
    historical.lifecycle.suspended_runtime = None;
    assert_eq!(
        MongoSandboxStore::fixture_verified_revive_source(&historical, &row),
        Err(SandboxStoreError::RetainedRuntimeUnverified)
    );
    for row in [doc! {}, doc! {"runtime_image": "different-image"}] {
        assert_eq!(
            MongoSandboxStore::fixture_verified_revive_source(&recovering, &row),
            Err(SandboxStoreError::RetainedRuntimeUnverified)
        );
    }
    assert_eq!(historical.lifecycle.home, active.lifecycle.home);
    assert!(!historical.lifecycle.home.unwrap().released);
}

#[tokio::test]
async fn stale_loss_observation_and_worker_cannot_suspend_a_newer_recovery() {
    let (fixture, active, _initial_now) = active_fixture().await;
    fixture.backend.restart_process().await;
    let now = after_durable_boundary(&active).await;
    reconcile(&fixture, now).await;
    let stale_loss = SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_runtime: active.runtime.clone(),
        native_retirement_finality: false,
        retain_runtime: true,
        interruption_cause: Default::default(),
        observed_at: rfc3339_at(now),
    };
    assert_eq!(
        fixture
            .harness
            .store
            .recover_runtime_loss(stale_loss)
            .await
            .unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    let expires = now + Duration::from_secs(2);
    let stale = fixture
        .harness
        .store
        .claim_sandbox_work(
            &active.id,
            "old-worker",
            rfc3339_at(now),
            rfc3339_at(expires),
        )
        .await
        .unwrap()
        .unwrap();
    let worker = fixture
        .harness
        .worker_with_adapter("new-worker", fixture.adapter(&runtime_image()));
    worker.run_due(expires).await.unwrap();
    let current = fixture.harness.stored(&active.id).await;
    let calls = fixture.backend.calls.snapshot();
    assert_eq!(
        fixture
            .harness
            .store
            .renew_sandbox_authority(
                &stale,
                &rfc3339_at(expires),
                &rfc3339_at(expires + Duration::from_secs(15)),
            )
            .await
            .unwrap(),
        None,
        "the stale worker cannot renew the lease needed to dispatch a receiver effect"
    );
    assert_eq!(fixture.harness.stored(&active.id).await, current);
    assert_eq!(fixture.backend.calls.snapshot(), calls);
}

#[tokio::test]
async fn missing_original_home_or_provider_object_never_creates_an_empty_replacement() {
    use crate::sandbox::runtime_attachment::retained_runtime_request;
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::SandboxStore;

    for missing in [api::VOLUME, api::MEMBER] {
        let store = InMemorySandboxStore::default();
        let mut active = MongoSandboxStore::retained_pause_fixture_sandbox();
        let native = fixture::NativeFixture::new(&mut active).await;
        store.create_sandbox(active.clone()).await.unwrap();
        assert_eq!(
            store.recover_runtime_loss(loss_of(&active)).await.unwrap(),
            SandboxRuntimeLossOutcome::RecoveryScheduled
        );
        let recovering = store.get_sandbox(&active.id).await.unwrap().unwrap();
        assert_eq!(recovering.status, SandboxStatus::Reviving);
        assert_eq!(
            recovering.retained_runtime_binding(),
            active.runtime.as_ref()
        );
        assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
        let request = retained_runtime_request(
            &recovering,
            recovering.retained_runtime_binding().unwrap(),
            "test",
        )
        .unwrap();
        {
            let mut state = native.api.state.lock().unwrap();
            state.rows.remove(api::POD).unwrap();
            state.rows.get_mut(api::MEMBER).unwrap()["spec"]["operatingMode"] =
                serde_json::json!("Suspended");
        }
        let policy = native.adapter.retained_startup_policy().unwrap();
        let original = policy
            .inspect_retained_startup_policy(&request)
            .await
            .unwrap();
        assert_eq!(original.generation, request.generation);
        let (first_call, inventory) = {
            let mut state = native.api.state.lock().unwrap();
            state.rows.remove(missing).unwrap();
            (state.calls.len(), state.rows.clone())
        };
        assert!(policy
            .inspect_retained_startup_policy(&request)
            .await
            .is_err());
        let state = native.api.state.lock().unwrap();
        let reads = &state.calls[first_call..];
        assert!(reads
            .iter()
            .any(|(method, path)| method == "GET" && path == missing));
        assert!(reads.iter().all(|(method, _)| method == "GET"));
        assert_eq!(
            state.rows, inventory,
            "missing original storage or compute cannot be replaced"
        );
    }
}

#[path = "fair_recovery_tests.rs"]
mod fair_recovery_tests;

mod k1_mongo;

#[path = "binding_opportunity_tests.rs"]
mod binding_opportunity_tests;

#[path = "binding_authority_tests.rs"]
mod binding_authority_tests;
