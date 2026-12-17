pub(super) mod terminal_event_tests;
use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ProviderObjectVersion, QuiescenceTarget, RollbackCause, TimeoutPersistence,
};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::sandboxes::sandbox_replacement_fields;
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use layer2_core::profiles::InMemoryProfileStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    FixedSandboxCredentialPrerequisite, HierarchyReadService, SandboxLifecycleResult,
    SandboxPolicy, SandboxService,
};
use layer2_core::{OperationClaim, OperationReservation, OperationStore, StoreError};
use serde_json::Value;
use std::time::{Duration, SystemTime};
use tower::ServiceExt;

struct Operations;
#[async_trait::async_trait]
impl OperationStore for Operations {
    async fn reserve(&self, _: &OperationClaim) -> Result<OperationReservation, StoreError> {
        Ok(OperationReservation::Acquired)
    }
    async fn complete(&self, _: &OperationClaim, _: Vec<u8>) -> Result<(), StoreError> {
        Ok(())
    }
}

fn router(store: Arc<MongoSandboxStore>) -> Router {
    router_with_operations(store, Arc::new(Operations))
}

pub(in crate::store::sandbox_mongo_integration_tests) fn router_with_operations(
    store: Arc<MongoSandboxStore>,
    operations: Arc<dyn OperationStore>,
) -> Router {
    let profiles = Arc::new(InMemoryProfileStore::default());
    layer1_public::rest::hierarchy_router(layer1_public::rest::HierarchyState::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles),
        HierarchyReadService::new(store),
        operations,
    ))
}

async fn call(
    app: &Router,
    id: &SandboxId,
    method: Method,
    owner: &str,
    expected: StatusCode,
) -> Value {
    call_path(
        app,
        &format!("/api/v1/sandboxes/{id}"),
        method,
        owner,
        expected,
    )
    .await
}

async fn call_path(
    app: &Router,
    path: &str,
    method: Method,
    owner: &str,
    expected: StatusCode,
) -> Value {
    keyed_call(
        app,
        path,
        method,
        owner,
        &uuid::Uuid::new_v4().to_string(),
        expected,
    )
    .await
}

pub(in crate::store::sandbox_mongo_integration_tests) async fn keyed_call(
    app: &Router,
    path: &str,
    method: Method,
    owner: &str,
    key: &str,
    expected: StatusCode,
) -> Value {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("Idempotency-Key", key)
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(SubjectId(owner.into())));
    request.extensions_mut().insert(Authorization::new([
        Capability::UseOwnSandboxes,
        Capability::DeleteOwnSandbox,
    ]));
    let response = tokio::time::timeout(Duration::from_secs(3), app.clone().oneshot(request))
        .await
        .unwrap()
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

pub(in crate::store::sandbox_mongo_integration_tests) async fn fail(
    store: &MongoSandboxStore,
    id: &SandboxId,
    at: &str,
) -> Sandbox {
    let current = store.get_sandbox(id).await.unwrap().unwrap();
    let mut ctx = store
        .read_admitted_sandbox_operation(id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    let phase = store.sandbox_phases(current.status.as_str());
    let marker = phase
        .mark_fencing_rollback(&ctx, Some(RollbackCause::EffectRefused))
        .await
        .unwrap();
    assert!(matches!(
        marker,
        Confirmed::Applied(RollbackCause::EffectRefused)
            | Confirmed::Replayed(RollbackCause::EffectRefused)
    ));
    ctx.lease.phase = OpExecPhase::FencingRollback;
    let mut failed = store.get_sandbox(id).await.unwrap().unwrap();
    failed.lifecycle.home_recovery = None;
    failed.lifecycle.paused_notice = None;
    if let Some(request) = failed
        .lifecycle
        .runtime_update
        .as_mut()
        .and_then(|update| update.request.as_mut())
    {
        request.retained_transition = None;
    }
    let failure = TypedFailure {
        class: "terminal_validation".into(),
        detail: "runtime rejected the lifecycle".into(),
    };
    failed
        .transition(SandboxStatus::Failed, at.into(), Some(failure))
        .unwrap();
    assert_eq!(
        terminal_event_tests::commit_failure(store, current.status.as_str(), &ctx, &failed, false)
            .await,
        Confirmed::Applied(())
    );
    assert_eq!(store.get_sandbox(id).await.unwrap(), Some(failed.clone()));
    failed
}

async fn admit_failure_fixture(store: &MongoSandboxStore, status: SandboxStatus) -> Sandbox {
    if status == SandboxStatus::Rotating {
        let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        let (original, ctx) = store.seed_active_image_update_fixture(&target).await;
        let admitted = store.get_sandbox(&original.id).await.unwrap().unwrap();
        assert_eq!(admitted.status, status);
        assert_eq!(admitted.in_flight_operation(), Some(&ctx.lease));
        return admitted;
    }
    let original = if status == SandboxStatus::Reviving {
        store
            .seed_retained_paused_sandbox("sbx_failed_lifecycle")
            .await
    } else {
        let active = MongoSandboxStore::retained_pause_fixture_sandbox();
        store.create_sandbox(active.clone()).await.unwrap();
        active
    };
    let now_ms = store
        .sandbox_phases(original.status.as_str())
        .server_time_ms()
        .await
        .unwrap();
    let at = layer2_core::rfc3339_at(
        std::time::UNIX_EPOCH + Duration::from_millis(now_ms.try_into().unwrap()),
    );
    let kind = match status {
        SandboxStatus::Pausing => MajorOpKind::PauseSandbox,
        SandboxStatus::Reviving => MajorOpKind::ReviveSandbox,
        _ => unreachable!(),
    };
    let lease = operation_lease("failed-lifecycle", kind, &at);
    let mut admitted = original.clone();
    match kind {
        MajorOpKind::PauseSandbox => admitted
            .begin_pause(at.clone(), None, lease.clone())
            .unwrap(),
        MajorOpKind::ReviveSandbox => {
            admitted.begin_revive(at.clone(), lease.clone()).unwrap();
            admitted.lifecycle.runtime_generation_high_water += 1;
        }
        _ => unreachable!(),
    }
    let quiescence_target = if kind == MajorOpKind::PauseSandbox {
        let runtime = admitted.runtime.as_ref().unwrap();
        QuiescenceTarget::RetainedRuntime {
            runtime_id: runtime.runtime_id.clone(),
            boot_id: runtime.boot_id.clone().unwrap(),
            home_identity: admitted
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
        }
    } else {
        let claim = admitted
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .native_pool
            .as_ref()
            .unwrap()
            .claim
            .as_ref()
            .unwrap();
        QuiescenceTarget::Allocation {
            allocation_id: admitted.id.to_string(),
            claim: Some(ProviderObjectVersion {
                uid: claim.uid.clone(),
                resource_version: claim.resource_version.clone(),
            }),
            controller: None,
        }
    };
    let mut fields = sandbox_replacement_fields(&admitted).unwrap();
    fields.extend(doc! {
        "op_lease": mongodb::bson::serialize_to_document(&lease).unwrap(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(admitted.id.as_str())),
        "owner_epoch": 1_i64,
        "runtime_generation": i64::try_from(admitted.lifecycle.runtime_generation_high_water).unwrap(),
        "op_quiescence_target": mongodb::bson::serialize_to_bson(&quiescence_target).unwrap(),
    });
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let wrote = store.sandboxes.update_one(
        doc! { "_id": original.id.as_str(), "revision": i64::try_from(original.revision).unwrap(), "op_lease": null },
        doc! { "$set": fields },
    ).session(&mut session).await.unwrap();
    assert_eq!(wrote.modified_count, 1);
    let appended = crate::store::sandbox_events::append_in_transaction(
        store,
        &mut session,
        &admitted.id,
        at,
        SandboxEventKind::StatusChanged {
            from: original.status,
            to: status,
        },
    )
    .await;
    assert!(
        appended.is_ok(),
        "failed lifecycle fixture must record its admission event"
    );
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    let read = store.get_sandbox(&admitted.id).await.unwrap().unwrap();
    assert_eq!(read.in_flight_operation(), Some(&lease));
    read
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn failed_lifecycle_history_survives_fresh_readers_and_owner_retirement() {
    for status in [
        SandboxStatus::Pausing,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
    ] {
        let (client, name) = database("failed_lifecycle").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let admitted = admit_failure_fixture(&store, status).await;
        store
            .seed_b5_retirement_issuance(
                &admitted,
                "mint_00000000-0000-4000-8000-000000000001",
                &"a".repeat(64),
            )
            .await;
        let before =
            SandboxLifecycleResult::observe(&admitted, None, SystemTime::now(), true).unwrap();
        let failed = fail(&store, &admitted.id, &layer2_core::now_rfc3339()).await;
        let row = store
            .sandboxes
            .find_one(doc! {"_id": failed.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert!(!row
            .get_document("record")
            .unwrap()
            .get_document("lifecycle")
            .unwrap()
            .contains_key("failed_operation"));
        let mut observed = None;
        for _ in 0..2 {
            let replica = Arc::new(
                MongoSandboxStore::open(&client, &name)
                    .await
                    .unwrap()
                    .enable_agent_ownership("fixture-owner-retirement".into())
                    .await
                    .unwrap(),
            );
            let retained = replica.get_sandbox(&failed.id).await.unwrap().unwrap();
            assert_eq!(retained, failed);
            let app = router(replica);
            let body = call(&app, &failed.id, Method::GET, "owner", StatusCode::OK).await;
            terminal_event_tests::assert_public_terminal(&app, &failed).await;
            let result = &body["lifecycle"]["result"];
            assert_eq!(result["state"], "failed");
            assert_eq!(result["code"], "lifecycle_failed");
            assert_eq!(result["continuing"], false);
            assert!(result.get("retry_after_seconds").is_none());
            let before = serde_json::to_value(&before).unwrap();
            for key in ["operation_id", "started_at", "result_due_at"] {
                assert_eq!(result[key], before[key]);
            }
            if let Some(previous) = observed.replace(body.clone()) {
                assert_eq!(previous, body);
            }
            call(
                &app,
                &failed.id,
                Method::GET,
                "other",
                StatusCode::NOT_FOUND,
            )
            .await;
            call(
                &app,
                &failed.id,
                Method::DELETE,
                "other",
                StatusCode::NOT_FOUND,
            )
            .await;
        }
        assert_eq!(
            store
                .sandboxes
                .find_one(doc! {"_id": failed.id.as_str()})
                .await
                .unwrap()
                .unwrap(),
            row
        );
        // A predecessor-shaped writer still uses the same CAS; a fresh observer
        // cannot attach a successor's history to the failed snapshot it was given.
        let replica = Arc::new(
            MongoSandboxStore::open(&client, &name)
                .await
                .unwrap()
                .enable_agent_ownership("fixture-owner-retirement".into())
                .await
                .unwrap(),
        );
        let app = router(replica.clone());
        let (observed, retired) = tokio::join!(
            store.lifecycle_result_admission(&failed),
            call(
                &app,
                &failed.id,
                Method::DELETE,
                "owner",
                StatusCode::ACCEPTED
            ),
        );
        if let Some(admission) = observed.unwrap() {
            assert_eq!(Some(admission.operation_id), before.operation_id);
            assert_eq!(Some(admission.requested_at), before.started_at);
        }
        assert_eq!(retired["status"], "retiring");
        assert_eq!(
            store.lifecycle_result_admission(&failed).await.unwrap(),
            None
        );
        let mut stale = failed.clone();
        stale.revision += 1;
        assert_eq!(
            store.save_sandbox(failed.revision, stale).await,
            Err(SandboxStoreError::Conflict)
        );
        client.database(&name).drop().await.unwrap();
    }
}

fn legacy_failure() -> Sandbox {
    let mut legacy = sandbox("sbx_legacy_failure");
    legacy
        .transition(
            SandboxStatus::Failed,
            TWO_MINUTES.into(),
            Some(TypedFailure {
                class: "terminal_validation".into(),
                detail: "historical failure".into(),
            }),
        )
        .unwrap();
    // A retained predecessor row whose event history cannot establish admission.
    legacy.revision = 1;
    legacy
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_failure_with_managed_key_requires_original_issuer_to_retire() {
    let (client, name) = database("failed_missing_issuer").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let legacy = legacy_failure();
    assert!(legacy.credential.current.is_some());
    store.create_sandbox(legacy.clone()).await.unwrap();
    let store = store
        .enable_agent_ownership("fixture-owner-retirement".into())
        .await
        .unwrap();
    let events = store.sandbox_events(&legacy.id, 0, 20).await.unwrap();
    assert_eq!(
        store
            .retire_owned_sandbox(&legacy, &layer2_core::now_rfc3339())
            .await,
        Err(SandboxStoreError::Corrupt(
            "managed key has no exact original issuer authority".into()
        ))
    );
    assert_eq!(
        store.sandbox_events(&legacy.id, 0, 20).await.unwrap(),
        events
    );
    assert_eq!(store.get_sandbox(&legacy.id).await.unwrap(), Some(legacy));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_failure_without_history_is_explicit_stable_and_deletable() {
    let (client, name) = database("failed_legacy").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut legacy = legacy_failure();
    // This predecessor failed before issuing any managed key.
    legacy.credential.key_generation = 0;
    legacy.credential.delivered = false;
    legacy.credential.current = None;
    store.create_sandbox(legacy.clone()).await.unwrap();
    let mut previous = None;
    for _ in 0..2 {
        let app = router(Arc::new(
            MongoSandboxStore::open(&client, &name).await.unwrap(),
        ));
        let body = call(&app, &legacy.id, Method::GET, "owner", StatusCode::OK).await;
        let result = &body["lifecycle"]["result"];
        assert_eq!(result["state"], "failed");
        assert_eq!(result["code"], "lifecycle_failed_admission_unavailable");
        assert_eq!(result["continuing"], false);
        assert_eq!(result["actions"], serde_json::json!(["observe", "retire"]));
        for field in [
            "operation_id",
            "started_at",
            "result_due_at",
            "retry_after_seconds",
        ] {
            assert!(result.get(field).is_none());
        }
        if let Some(previous) = previous.replace(body.clone()) {
            assert_eq!(previous, body);
        }
        call(
            &app,
            &legacy.id,
            Method::GET,
            "other",
            StatusCode::NOT_FOUND,
        )
        .await;
    }
    let app = router(Arc::new(
        MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .enable_agent_ownership("fixture-owner-retirement".into())
            .await
            .unwrap(),
    ));
    call(
        &app,
        &legacy.id,
        Method::DELETE,
        "owner",
        StatusCode::ACCEPTED,
    )
    .await;
    client.database(&name).drop().await.unwrap();
}
