use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::{
    retained_dispatch_fixture_scope, retained_fixture_scope,
};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer2_core::sandbox::agent_io::AgentCommandStore;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::AgentConversationStore;
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::AdapterError;

#[path = "runtime_update_reopen_relay_tests.rs"]
mod relay;
pub(crate) use relay::exercise_runtime_update_reopen_http;

#[tokio::test]
async fn runtime_update_distinguishes_inspector_refusal_from_denied_provider_access() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use layer2_core::sandbox::{
        SandboxRuntimeUpdateService, SandboxUnpublishedRecoverySnapshot,
        SandboxUnpublishedRecoveryVerifier, TypedFailure,
    };
    use tower::ServiceExt;

    enum Inspection {
        AccessDenied,
        UnownedProcess,
    }

    struct Verifier {
        inspection: Inspection,
        calls: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl SandboxUnpublishedRecoveryVerifier for Verifier {
        async fn verify(
            &self,
            snapshot: &SandboxUnpublishedRecoverySnapshot,
        ) -> Result<layer2_core::sandbox::SandboxUnpublishedRecoveryProof, SandboxStoreError>
        {
            snapshot.validate()?;
            self.calls.fetch_add(1, Ordering::SeqCst);
            match self.inspection {
                Inspection::AccessDenied => Err(SandboxStoreError::Unavailable(
                    "fixture inspector unavailable".into(),
                )),
                Inspection::UnownedProcess => Err(SandboxStoreError::InvalidTransaction(
                    "fixture process ownership refused",
                )),
            }
        }
    }

    let fixture = Fixture::new().await;
    let mut parked = crate::store::MongoSandboxStore::retained_pause_fixture_sandbox();
    parked.status = SandboxStatus::Failed;
    parked.failure = Some(TypedFailure {
        class: "restore_failed".into(),
        detail: "fixture startup did not publish".into(),
    });
    parked.runtime.as_mut().unwrap().provision_generation = Some(2);
    parked.lifecycle.runtime_generation_high_water = 2;
    parked.validate().unwrap();
    assert!(parked.unpublished_recovery_candidate());
    fixture
        .harness
        .store
        .create_sandbox(parked.clone())
        .await
        .unwrap();

    let mut agent = lifecycle_queue_tests::ready_agent(&parked, SystemTime::now());
    agent.status = AgentStatus::Paused;
    agent.conversation.runtime_generation = Some(1);
    fixture
        .harness
        .store
        .create_agent(agent.clone())
        .await
        .unwrap();
    let store = &fixture.harness.store;
    let events = store.sandbox_events(&parked.id, 0, 200).await.unwrap();
    for (inspection, expected_status, expected_code) in [
        (
            Inspection::AccessDenied,
            StatusCode::SERVICE_UNAVAILABLE,
            "hierarchy_service_unavailable",
        ),
        (
            Inspection::UnownedProcess,
            StatusCode::CONFLICT,
            "runtime_update_not_available",
        ),
    ] {
        let calls = Arc::new(AtomicUsize::new(0));
        let router = layer1_public::rest::hierarchy_router(
            super::super::reopen_retirement_tests::hierarchy_state(&fixture).with_runtime_updates(
                Arc::new(
                    SandboxRuntimeUpdateService::new(fixture.harness.store.clone(), TARGET.into())
                        .with_unpublished_recovery(Arc::new(Verifier {
                            inspection,
                            calls: calls.clone(),
                        })),
                ),
            ),
        );
        let mut request = Request::post(format!("/api/v1/sandboxes/{}/runtime-update", parked.id))
            .header("Content-Type", "application/json")
            .header("Idempotency-Key", uuid::Uuid::new_v4().to_string())
            .body(Body::from(
                serde_json::json!({"target_version": TARGET}).to_string(),
            ))
            .unwrap();
        request
            .extensions_mut()
            .insert(layer1_public::AuthenticatedSubject(parked.owner.clone()));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        let response = router.oneshot(request).await.unwrap();
        let status = response.status();
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(status, expected_status, "{body}");
        assert_eq!(body["code"], expected_code);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.harness.stored(&parked.id).await, parked);
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            store.sandbox_events(&parked.id, 0, 200).await.unwrap(),
            events
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_batch_refusal_preserves_custody_and_replays_without_moving_output() {
    Box::pin(revive_batch_refusal_preserves_custody_and_replays_without_moving_output_scenario()).await;
}

async fn revive_batch_refusal_preserves_custody_and_replays_without_moving_output_scenario() {
    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let at = layer2_core::now_rfc3339();
    let (parent, lease, mut agent, command, tombstones) = store.admit_reopen_fixture(&at).await;
    agent.hydrate_operation_lease(Some(lease.clone()));
    let ctx = store
        .read_admitted_sandbox_operation(
            &parent.id,
            layer2_core::sandbox_shard_id(parent.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease, lease);
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(parent.pending_followup_update(), None);
    assert!(parent.runtime.is_none());

    let source = parent.retained_runtime_binding().unwrap();
    let provider = Arc::new(super::super::status_reuse_tests::ReviveRuntime::new(
        &parent,
        ctx.runtime_generation,
    ));
    let worker = retained_worker(store.clone(), provider).await;
    let (handle, observed) = retained_fixture_scope(
        &store,
        &ctx,
        "1",
        worker.resume_retained_sandbox(
            &store,
            &ctx,
            &parent,
            &source.runtime_version,
            ctx.runtime_generation,
            None,
        ),
    )
    .await
    .unwrap();
    let runtime = RuntimeIdentity {
        sandbox_id: observed.sandbox_id.clone(),
        generation: observed.generation,
        home_identity: observed.home_identity.clone(),
        boot_id: observed.boot_id.clone(),
    };
    let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
        runtime.clone(),
        true,
    ));
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let now = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let make_batch = || {
        SandboxWorker::retained_reopen_fixture_batch(
            &lease,
            runtime.clone(),
            &agent,
            tombstones.clone(),
            now,
        )
    };
    let cursor = store.agent_message_checkpoint(&agent.id).await.unwrap();
    let command_id = &command.receipt.envelope.command_id;
    assert!(matches!(
        retained_dispatch_fixture_scope(
            &store,
            &ctx,
            worker.dispatch_retained_reopen(
                &store,
                &ctx,
                &parent,
                &handle,
                &observed,
                make_batch(),
            ),
        )
        .await,
        Err(AdapterError::Unavailable(_))
    ));
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    assert_eq!(
        store.agent_message_checkpoint(&agent.id).await.unwrap(),
        cursor
    );
    assert_eq!(
        store.get_command(command_id).await.unwrap(),
        Some(command.clone())
    );

    let receipt = retained_dispatch_fixture_scope(
        &store,
        &ctx,
        worker.dispatch_retained_reopen(&store, &ctx, &parent, &handle, &observed, make_batch()),
    )
    .await
    .unwrap();
    assert_eq!(adapter.executions(), 1);
    assert_eq!(
        receipt
            .publish(&store, &ctx, now, &layer2_core::now_rfc3339())
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let active = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.lifecycle.home, parent.lifecycle.home);
    let binding = active.runtime.unwrap();
    assert_eq!(binding.runtime_id, source.runtime_id);
    assert_eq!(binding.runtime_version, source.runtime_version);
    assert_eq!(binding.boot_id.as_deref(), Some(runtime.boot_id.as_str()));
    let reopened = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(
        reopened.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        reopened.conversation.runtime_generation,
        Some(runtime.generation)
    );
    assert_eq!(reopened.status, AgentStatus::Ready);
    assert_eq!(
        store.agent_message_checkpoint(&agent.id).await.unwrap(),
        cursor
    );
    client.database(&name).drop().await.unwrap();
}
