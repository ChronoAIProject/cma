use super::*;
use serde_json::json;

#[path = "agent_lifecycle_workspace_fixture.rs"]
pub(in crate::agent_lifecycle) mod fixture;

#[path = "agent_lifecycle_workspace_mongo_tests.rs"]
mod mongo;
#[path = "agent_lifecycle_quota_tests.rs"]
mod quota;

#[path = "agent_lifecycle_bootstrap_tests.rs"]
mod bootstrap;
#[path = "agent_lifecycle_title_tests.rs"]
mod title_tests;

fn request(value: serde_json::Value) -> AgentLifecycleCreateRequest {
    serde_json::from_value(value).unwrap()
}

async fn paused_update_replays_pinned_intent() {
    use crate::store::sandbox_maintenance::retained_transition::tests::retained_fixture;
    use crate::store::{MongoOperationStore, MongoSandboxStore};
    use axum::{
        body::{to_bytes, Body},
        http::{Method, Request, StatusCode},
    };
    use layer1_public::rest::{hierarchy_router, HierarchyState};
    use layer2_core::profiles::InMemoryProfileStore;
    use layer2_core::sandbox::{
        store::SandboxStore, FixedSandboxCredentialPrerequisite, HierarchyReadService,
        SandboxPolicy, SandboxRuntimeUpdateService,
    };
    use tower::ServiceExt;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!("cma_c1b_update_{}", uuid::Uuid::new_v4().simple()));
    let store = Arc::new(
        MongoSandboxStore::open(&client, database.name())
            .await
            .unwrap(),
    );
    let (paused, _) = retained_fixture(&store, "sbx_c1b_update").await;
    let original = &paused.retained_runtime_binding().unwrap().runtime_version;
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let newer = format!("registry.example/runtime@sha256:{}", "c".repeat(64));
    let operations = Arc::new(
        MongoOperationStore::open_for_test(&client, database.name())
            .await
            .unwrap(),
    );
    let router = |latest: String| {
        let profiles = Arc::new(InMemoryProfileStore::default());
        hierarchy_router(
            HierarchyState::new(
                SandboxService::new(
                    store.clone(),
                    profiles.clone(),
                    SandboxPolicy::default(),
                    Arc::new(FixedSandboxCredentialPrerequisite::Ready),
                ),
                WorkspaceService::new(store.clone(), profiles),
                HierarchyReadService::new(store.clone()),
                operations.clone(),
            )
            .with_runtime_updates(Arc::new(SandboxRuntimeUpdateService::new(
                store.clone(),
                latest,
            ))),
        )
    };
    let call = |method: Method, subject: layer2_core::SubjectId| {
        let mut request = if method == Method::POST {
            Request::post(format!("/api/v1/sandboxes/{}/runtime-update", paused.id))
                .header("Idempotency-Key", "c1b-pinned-intent")
                .header("Content-Type", "application/json")
                .body(Body::from(json!({ "target_version": target }).to_string()))
                .unwrap()
        } else {
            Request::get(format!("/api/v1/sandboxes/{}", paused.id))
                .body(Body::empty())
                .unwrap()
        };
        request
            .extensions_mut()
            .insert(layer1_public::AuthenticatedSubject(subject));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        request
    };
    let first = router(target.clone())
        .oneshot(call(Method::POST, paused.owner.clone()))
        .await
        .unwrap();
    let first_status = first.status();
    let first = to_bytes(first.into_body(), 64 * 1024).await.unwrap();
    assert_eq!(
        first_status,
        StatusCode::ACCEPTED,
        "{}",
        String::from_utf8_lossy(&first)
    );
    let view: serde_json::Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(view["status"], "reviving");
    assert_eq!(view["runtime_update"]["state"], "queued");
    assert_eq!(view["runtime_update"]["current_version"], original.as_str());
    assert_eq!(view["runtime_update"]["target_version"], target);

    let admitted = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(admitted.status, SandboxStatus::Reviving);
    let intent = admitted
        .runtime_update_request()
        .expect("durable update intent");
    assert_eq!(intent.target_version, target);
    assert!(intent.completed_at.is_none());
    assert_eq!(
        admitted.retained_runtime_binding().unwrap().runtime_version,
        *original
    );
    assert_eq!(admitted.lifecycle.home, paused.lifecycle.home);
    assert_eq!(admitted.profile, paused.profile);

    let restarted = router(newer.clone());
    let repeated = restarted
        .clone()
        .oneshot(call(Method::POST, paused.owner.clone()))
        .await
        .unwrap();
    assert_eq!(repeated.status(), StatusCode::ACCEPTED);
    assert_eq!(
        to_bytes(repeated.into_body(), 64 * 1024).await.unwrap(),
        first
    );
    assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(admitted));

    let observed = restarted
        .clone()
        .oneshot(call(Method::GET, paused.owner.clone()))
        .await
        .unwrap();
    assert_eq!(observed.status(), StatusCode::OK);
    let observed: serde_json::Value =
        serde_json::from_slice(&to_bytes(observed.into_body(), 64 * 1024).await.unwrap()).unwrap();
    assert_eq!(observed["runtime_update"]["target_version"], target);
    assert_eq!(observed["runtime_update"]["latest_version"], newer);
    let denied = restarted
        .oneshot(call(Method::GET, SubjectId::new("other-owner")))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    database.drop().await.unwrap();
}

#[test]
fn contextual_requests_inherit_image_and_only_existing_key_scope() {
    let valid = request(json!({"name":"Second Agent", "workspace_id":"wk_existing"}));
    validate_request(&valid).unwrap();
    validate_scopes(
        &valid,
        &[
            layer2_core::ServiceId::new("github"),
            layer2_core::ServiceId::new("chrono-llm-public"),
            layer2_core::ServiceId::new("ornn-api"),
        ],
    )
    .unwrap();
    let subset = request(
        json!({"name":"Second Agent","workspace_id":"wk_existing", "profile":{"permissions":{"services":["github"]}}}),
    );
    validate_scopes(
        &subset,
        &[
            layer2_core::ServiceId::new("github"),
            layer2_core::ServiceId::new("calendar"),
            layer2_core::ServiceId::new("chrono-llm-public"),
            layer2_core::ServiceId::new("ornn-api"),
        ],
    )
    .unwrap();
    assert!(matches!(
        validate_scopes(&subset, &[]),
        Err(AgentLifecycleProvisioningError::Invalid(_))
    ));
    for invalid in [
        json!({"name":"Second Agent","workspace_id":"wk_existing","image":{"id":"image"}}),
        json!({"name":"Second Agent","workspace_id":"wk_existing","sandbox_id":"sbx_existing"}),
        json!({"name":"Second Agent","workspace_id":""}),
        json!({"name":"Second Agent","workspace_id":"wk /other"}),
    ] {
        assert!(matches!(
            validate_request(&request(invalid)),
            Err(AgentLifecycleProvisioningError::Invalid(_))
        ));
    }
}

#[test]
fn contextual_permission_and_readiness_errors_do_not_retry_forever() {
    use layer2_core::sandbox::AgentServiceError;
    assert!(matches!(
        contextual_error(AgentServiceError::WorkspaceNotFound, "wk_hidden"),
        AgentLifecycleProvisioningError::Forbidden
    ));
    assert!(matches!(
        contextual_error(AgentServiceError::WorkspaceNotReady, "wk_pending"),
        AgentLifecycleProvisioningError::Conflict(_)
    ));
    assert!(matches!(
        contextual_error(
            AgentServiceError::LimitReached { limit: 1, live: 1 },
            "wk_full"
        ),
        AgentLifecycleProvisioningError::Conflict(_)
    ));
}

#[tokio::test]
async fn lifecycle_callback_distinguishes_unknown_retained_deleted_and_missing_agents() {
    use layer2_core::sandbox::{
        store::{AgentStore, InMemorySandboxStore},
        Agent, AgentStatus,
    };
    let store = InMemorySandboxStore::default();
    let origin = layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap();
    let mut agent: Agent = serde_json::from_value(json!({
        "id":"agt_page", "worktree_id":"wkt_page", "workspace_id":"wks_page", "sandbox_id":"sbx_page",
        "owner":"owner", "creation_key":"page", "creation_fingerprint":"a".repeat(64),
        "profile":{"id":"agp_page", "revision":1, "digest":"b".repeat(64), "content":{
            "thinking_effort":"high", "permission_level":"autonomous"
        }},
        "status":"starting", "conversation":{"last_seq":0,"queued_messages":[]},
        "work":layer2_core::sandbox::AgentWorkState::new(layer2_core::sandbox::AgentWorkStep::None, layer2_core::now_rfc3339()),
        "created_at":"2026-11-04T00:00:00Z", "updated_at":"2026-11-04T00:00:00Z",
        "origin":{"type":"manual"}, "revision":1
    })).unwrap();
    store.create_agent(agent.clone()).await.unwrap();
    for (id, expected) in [
        (None, None),
        (
            Some("agt_page"),
            Some(json!("https://cma.example/agents/agt_page")),
        ),
        (Some("agt_missing"), Some(serde_json::Value::Null)),
        (Some("agt_page"), Some(serde_json::Value::Null)),
    ] {
        if expected == Some(serde_json::Value::Null) && id == Some("agt_page") {
            agent.status = AgentStatus::Deleted;
            agent.revision += 1;
            store.save_agent(1, agent.clone()).await.unwrap();
        }
        let view = AgentLifecycleOperationView {
            accepted_at: None,
            failure: None,
            id: "operation".into(),
            status: "running".into(),
            phase: "agent_startup".into(),
            agent_id: id.map(Into::into),
            error: None,
            events: vec![],
            connection: None,
            callback_url: progress::callback_url(&store, &origin, "operation", id).await,
        };
        assert_eq!(
            serde_json::to_value(view)
                .unwrap()
                .get("callback_url")
                .cloned(),
            expected
        );
    }
}
