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
    use crate::sandbox::worker::lifecycle::reopen_owned::{ReopenAttempt, ReopenAuthority};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::SandboxStore;
    use layer3_adapter::wire::v4::RuntimeIdentity;

    let store = InMemorySandboxStore::default();
    let active = MongoSandboxStore::retained_pause_fixture_sandbox();
    let source = active.runtime.as_ref().unwrap();
    let mut agent = lifecycle_queue_tests::ready_agent(&active, SystemTime::now());
    agent.conversation.runtime_generation = source.provision_generation;
    store.create_sandbox(active.clone()).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();

    let loss = loss_of(&active);
    assert_eq!(
        store.recover_runtime_loss(loss.clone()).await.unwrap(),
        SandboxRuntimeLossOutcome::RecoveryScheduled
    );
    let recovering = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(recovering.status, SandboxStatus::Reviving);
    assert!(recovering.runtime.is_none());
    assert_eq!(recovering.retained_runtime_binding(), Some(source));
    assert_eq!(recovering.lifecycle.home, active.lifecycle.home);
    let interruption = recovering.lifecycle.interruption.as_ref().unwrap();
    assert_eq!(
        interruption.cause,
        layer2_core::sandbox::SandboxInterruptionCause::RuntimeUnavailable
    );
    assert_eq!(interruption.detected_at, loss.observed_at);
    assert_eq!(
        interruption.memory_limit_mib,
        active.profile.content.memory_mib
    );
    assert_eq!(
        store.recover_runtime_loss(loss).await.unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(recovering.clone())
    );

    let paused = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(paused.status, AgentStatus::Paused);
    assert_eq!(
        paused.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    let lease = recovering.in_flight_operation().unwrap();
    let home = recovering.retained_home_recovery().unwrap();
    recovering.verify_revive_home(home, lease).unwrap();
    let generation = recovering.lifecycle.runtime_generation_high_water;
    assert!(generation > source.provision_generation.unwrap());
    let runtime = RuntimeIdentity {
        sandbox_id: active.id.to_string(),
        generation,
        home_identity: home.home_identity.clone(),
        boot_id: "b".repeat(32),
    };
    assert_ne!(source.boot_id.as_ref(), Some(&runtime.boot_id));
    let handle = RuntimeHandle::new(&source.runtime_id);
    let adapter = SandboxWorker::retained_reopen_fixture_runtime(runtime.clone(), true);
    let now_ms = lease.lease_until_ms - 1;
    let batch = || {
        SandboxWorker::retained_reopen_fixture_batch(
            lease,
            runtime.clone(),
            &paused,
            Vec::new(),
            now_ms,
        )
    };
    let admitted = batch().dispatch_identity(&handle).unwrap();
    assert!(matches!(
        batch().send(&adapter, &handle, &admitted).await,
        Err(layer3_adapter::AdapterError::Unavailable(_))
    ));
    let replay = batch().send(&adapter, &handle, &admitted).await.unwrap();
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    let verified = replay
        .verify_publication(
            &ReopenAuthority {
                lease,
                originating_fence: lease.originating_fence(),
                owner_epoch: 1,
                runtime,
                attempt: ReopenAttempt::Revive,
                now_ms,
            },
            &handle,
            &[current],
        )
        .unwrap();
    let attachment = verified.attachment_identity(&agent.id).unwrap();
    assert_eq!(attachment.runtime, handle);
    assert_eq!(
        Some(attachment.conversation_id.0.as_ref()),
        agent.conversation.conversation_id.as_deref()
    );
    assert_eq!(adapter.executions(), 1);
}

fn loss_of(active: &Sandbox) -> SandboxRuntimeLossRequest {
    SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_lease: active.operation_lease().cloned(),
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
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};

    let store = InMemorySandboxStore::default();
    let active = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(active.clone()).await.unwrap();
    let observed = loss_of(&active);
    assert_eq!(
        store.recover_runtime_loss(observed.clone()).await.unwrap(),
        SandboxRuntimeLossOutcome::RecoveryScheduled
    );
    let mut recovering = store.get_sandbox(&active.id).await.unwrap().unwrap();
    let events = store.sandbox_events(&active.id, 0, 50).await.unwrap();
    assert_eq!(
        store.recover_runtime_loss(observed).await.unwrap(),
        SandboxRuntimeLossOutcome::Superseded,
    );
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(recovering.clone())
    );
    assert_eq!(
        store.sandbox_events(&active.id, 0, 50).await.unwrap(),
        events
    );

    // The dispatch readback and worker both qualify this exact numbered lease.
    // Keep the same Home and operation so only the expired worker's custody changes.
    let source = recovering.retained_home_recovery().unwrap().clone();
    let first = recovering.in_flight_operation().unwrap().clone();
    recovering.verify_revive_home(&source, &first).unwrap();
    let peer = first
        .take_over("successor".into(), first.lease_until_ms)
        .unwrap();
    assert_eq!(peer.op_id, first.op_id);
    assert_eq!(peer.op_fence, first.op_fence + 1);
    recovering.hydrate_operation_lease(Some(peer.clone()));
    assert!(recovering.verify_revive_home(&source, &first).is_err());
    recovering.verify_revive_home(&source, &peer).unwrap();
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
