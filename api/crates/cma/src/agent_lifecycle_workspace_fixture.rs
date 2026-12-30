use super::*;
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::profiles::WorkspaceLocation;
use layer2_core::resource_access::{CredentialContext, CredentialSource, ResourceActor};
use layer2_core::sandbox::store::{
    AgentServiceStore, InMemorySandboxStore, SandboxServiceStore, SandboxStore,
    WorkspaceServiceStore, WorkspaceStore,
};
use layer2_core::sandbox::*;
use layer2_core::{RuntimeCapabilities, RuntimeCapability, ServiceId};

struct Registry;
#[async_trait]
impl AgentRuntimeRegistry for Registry {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Err(AgentRuntimeError::NotFound)
    }
    async fn fence(&self, _: &AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

pub(super) fn context(subject: &str) -> CallerContext {
    CallerContext {
        caller: Caller::new(
            SubjectId::new(subject),
            Authorization::new([Capability::UseOwnSandboxes]),
        ),
        credential: CredentialContext {
            issuer: "fixture".into(),
            subject: SubjectId::new(subject),
            credential_id: "original-credential".into(),
        },
        credential_source: CredentialSource::Independent { expires_at: None },
        actor: ResourceActor::Api {
            subject: SubjectId::new(subject),
            delegation_id: None,
        },
        memberships: vec![],
    }
}

pub(super) fn facade(
    store: Arc<InMemorySandboxStore>,
    profiles: Arc<crate::store::MongoProfileStore>,
    operations: Arc<MongoAgentLifecycleStore>,
) -> Arc<InlineAgentLifecycle> {
    facade_with_limit(
        store,
        profiles,
        operations,
        SandboxPolicy::default().max_sandboxes_per_owner,
        FixedSandboxCredentialPrerequisite::SetupRequired,
    )
}

pub(crate) async fn creation_test_router(
    database: &mongodb::Database,
    operations: Arc<MongoAgentLifecycleStore>,
) -> (axum::Router, tokio::sync::OwnedSemaphorePermit) {
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(
        crate::store::MongoProfileStore::open(database.client(), database.name())
            .await
            .unwrap(),
    );
    let service = facade(store.clone(), profiles.clone(), operations);
    let slots = service
        .worker_slots
        .clone()
        .acquire_many_owned(crate::store::DISCOVERY_BATCH as u32)
        .await
        .unwrap();
    let routes = creation_routes(database, store, profiles, service).await;
    (routes, slots)
}

pub(super) async fn creation_routes(
    database: &mongodb::Database,
    store: Arc<InMemorySandboxStore>,
    profiles: Arc<crate::store::MongoProfileStore>,
    service: Arc<InlineAgentLifecycle>,
) -> axum::Router {
    let records = Arc::new(
        crate::store::MongoOperationStore::open_for_test(database.client(), database.name())
            .await
            .unwrap(),
    );
    let mut owner = context("owner");
    owner.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    crate::projections::AgentProjectionServices::new(
        service.agent_page_origin.clone(),
        store,
        profiles,
        Arc::new(Registry),
        Arc::new(crate::projections::UnavailableSandboxResources),
        RuntimeCapabilities::new([RuntimeCapability::Conversation]),
    )
    .with_lifecycle(service.clone())
    .with_lifecycle_operations(service)
    .router(records)
    .layer(axum::Extension(layer1_public::AuthenticatedSubject(
        owner.caller.subject.clone(),
    )))
    .layer(axum::Extension(owner.caller.authorization.clone()))
    .layer(axum::Extension(owner))
}

pub(super) fn facade_with_limit(
    store: Arc<InMemorySandboxStore>,
    profiles: Arc<crate::store::MongoProfileStore>,
    operations: Arc<MongoAgentLifecycleStore>,
    limit: u16,
    credentials: impl layer2_core::sandbox::SandboxCredentialPrerequisite + 'static,
) -> Arc<InlineAgentLifecycle> {
    facade_with_resolver(
        store,
        profiles,
        operations,
        limit,
        credentials,
        Arc::new(RetiredImageResolver),
    )
}

pub(super) fn facade_with_resolver<S>(
    store: Arc<S>,
    profiles: Arc<crate::store::MongoProfileStore>,
    operations: Arc<MongoAgentLifecycleStore>,
    limit: u16,
    credentials: impl layer2_core::sandbox::SandboxCredentialPrerequisite + 'static,
    resolver: Arc<dyn ImageResolver>,
) -> Arc<InlineAgentLifecycle>
where
    S: AgentServiceStore + SandboxServiceStore + WorkspaceServiceStore + 'static,
{
    InlineAgentLifecycle::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy {
                max_sandboxes_per_owner: limit,
                ..SandboxPolicy::default()
            },
            Arc::new(credentials),
        ),
        WorkspaceService::new(store.clone(), profiles.clone()),
        AgentService::new(
            store.clone(),
            profiles.clone(),
            Arc::new(Registry),
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        ),
        store,
        layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
        profiles,
        resolver,
        ProfileCapacityBounds {
            min_cpu_millis: 100,
            max_cpu_millis: 8000,
            min_memory_mib: 128,
            max_memory_mib: 16384,
        },
        layer3_adapter::SandboxCapacity::default(),
        None,
        Arc::new(PublicValueTestScanner([])),
        operations,
        None,
        None,
    )
}

pub(crate) async fn reserve_phase_c_workspace_for_test(
    store: Arc<crate::store::MongoSandboxStore>,
    profiles: Arc<crate::store::MongoProfileStore>,
    database: &mongodb::Database,
    sandbox: &Sandbox,
    workspace: &WorkspaceProfileRef,
    operation_id: &str,
) -> Result<layer2_core::WorkspaceId, AgentLifecycleProvisioningError> {
    let operations = Arc::new(MongoAgentLifecycleStore::open(database).await.unwrap());
    let service = facade_with_resolver(
        store,
        profiles,
        operations,
        SandboxPolicy::default().max_sandboxes_per_owner,
        FixedSandboxCredentialPrerequisite::Ready,
        Arc::new(RetiredImageResolver),
    );
    service
        .reserve_bootstrap_workspace(
            &context(sandbox.owner.as_str()).caller,
            &sandbox.id,
            &SandboxProfileRef::new(sandbox.profile.id.clone(), sandbox.profile.revision),
            workspace,
            operation_id,
            None,
        )
        .await
}

pub(in crate::agent_lifecycle) async fn seed(store: &InMemorySandboxStore) -> Workspace {
    use crate::auth::test_resources;

    let mut sandbox = test_resources::sandbox("sbx_existing", "owner");
    sandbox.name = "Existing".into();
    sandbox.profile.id = SandboxProfileId("sbp_existing".into());
    sandbox.profile.content.memory_mib = 1_024;
    sandbox.profile.content.service_scopes = ["github", "chrono-llm-public", "ornn-api"]
        .into_iter()
        .map(ServiceId::new)
        .collect();
    sandbox.credential.reaches = sandbox.profile.content.service_scopes.clone();
    sandbox.profile.content.max_workspaces = 4;
    sandbox.profile.content.max_agents_per_workspace = 4;
    sandbox.limits = SandboxLimits {
        max_workspaces: 4,
        max_agents_per_workspace: 4,
    };
    store.create_sandbox(sandbox.clone()).await.unwrap();

    let mut workspace =
        test_resources::workspace("wk_existing", sandbox.id.as_str(), sandbox.owner.as_str());
    workspace.name = "project".into();
    workspace.path = "/home/cma/project".into();
    workspace.profile.id = WorkspaceProfileId("wkp_existing".into());
    workspace.profile.content.name.clone_from(&workspace.name);
    workspace.profile.content.location = WorkspaceLocation::Directory {
        name: workspace.name.clone(),
    };
    workspace.resolved_commit = Some("a".repeat(40));
    store.create_workspace(workspace.clone()).await.unwrap();
    workspace
}

pub(super) fn task_policy() -> Arc<layer2_core::sandbox::task_experience::TaskExperiencePolicy> {
    Arc::new(
        serde_json::from_value(json!({
            "mode":"accounts", "accounts":["owner"], "capabilities":["task_home_admission"]
        }))
        .unwrap(),
    )
}

/// Make the recorded wait due without granting a claim or bypassing connection checks.
pub(super) async fn release_connection_wait(database: &mongodb::Database, id: &str) {
    use mongodb::bson::{doc, Bson, Document};

    let update = database
        .collection::<Document>("agent_lifecycle_operations")
        .update_one(
            doc! { "_id": id, "status": "waiting_for_connection" },
            doc! { "$set": { "retry_at": Bson::Null } },
        )
        .await
        .unwrap();
    assert_eq!(update.matched_count, 1);
}

pub(super) async fn assert_forbidden_creation_replay(
    app: axum::Router,
    request: &AgentLifecycleCreateRequest,
    key: &str,
) {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    let response = app
        .oneshot(
            Request::post("/api/v1/agents")
                .header("Content-Type", "application/json")
                .header("Idempotency-Key", key)
                .body(Body::from(serde_json::to_vec(request).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["code"], "permission_denied");
    assert!(body.get("id").is_none());
    assert!(body.get("agent_id").is_none());
}

pub(super) async fn personal_account_authority_is_not_persisted_in_lifecycle_capabilities() {
    use axum::{body::Body, http::Request, routing::post, Extension, Json, Router};
    use layer1_public::AuthenticatedCaller;
    use tower::ServiceExt;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_lifecycle_authority_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(
        crate::store::MongoProfileStore::open(&client, db.name())
            .await
            .unwrap(),
    );
    let workspace = seed(&store).await;
    let service = facade(store, profiles, operations.clone());
    let _slots = service
        .worker_slots
        .clone()
        .acquire_many_owned(crate::store::DISCOVERY_BATCH as u32)
        .await
        .unwrap();
    let auth = crate::auth::AuthState::in_memory(
        crate::auth::http_projection::PROJECTION,
        crate::auth::AuthMode::Trusted {
            subject: "owner".into(),
        },
        None,
    )
    .with_account_deletion_enabled(true);
    let app = Router::new()
        .route(
            "/api/v1/agent-lifecycle-fixture",
            post({
                let service = service.clone();
                move |AuthenticatedCaller(caller): AuthenticatedCaller,
                      Extension(context): Extension<CallerContext>| {
                    let service = service.clone();
                    let workspace = workspace.id.to_string();
                    async move {
                        let request = super::request(
                            json!({"name":"Captured authority", "workspace_id":workspace}),
                        );
                        let result = service
                            .create(&caller, Some(&context), None, request, "personal-lifecycle")
                            .await;
                        match result {
                            Ok(receipt) => (
                                axum::http::StatusCode::ACCEPTED,
                                Json(json!({"id":receipt.id})),
                            ),
                            Err(error) => (
                                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                                Json(json!({"error":format!("{error:?}")})),
                            ),
                        }
                    }
                }
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            auth,
            crate::auth::attach_subject,
        ));
    let response = app
        .oneshot(
            Request::post("/api/v1/agent-lifecycle-fixture")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 16384)
        .await
        .unwrap();
    assert_eq!(status, 202, "{}", String::from_utf8_lossy(&body));
    let receipt: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let record = operations
        .read_for_owner(&SubjectId::new("owner"), receipt["id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    let captured = serde_json::to_value(record.input.capabilities).unwrap();
    assert!(!captured
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "delete_own_account"));
    assert!(captured
        .as_array()
        .unwrap()
        .iter()
        .any(|value| value == "use_own_sandboxes"));
    db.drop().await.unwrap();
}

pub(super) async fn admitted_session_guidance_survives_retry_after_selection_is_disabled() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("cma_guidance_{}", uuid::Uuid::new_v4().simple()));
    let store = Arc::new(InMemorySandboxStore::default());
    let workspace = seed(&store).await;
    let owner = context("owner");
    let request = super::request(json!({
        "name": "Guidance",
        "workspace_id": workspace.id.as_str(),
        "profile": {"system_prompt": "  exact owner prompt\n"},
    }));
    let mut first_id = None;
    for enabled in [true, false] {
        let operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
        let profiles = Arc::new(
            crate::store::MongoProfileStore::open(&client, db.name())
                .await
                .unwrap(),
        );
        let service = facade(store.clone(), profiles, operations.clone())
            .with_session_guidance(false, enabled);
        let _slots = service
            .worker_slots
            .clone()
            .acquire_many_owned(crate::store::DISCOVERY_BATCH as u32)
            .await
            .unwrap();
        let receipt = service
            .create(
                &owner.caller,
                Some(&owner),
                None,
                request.clone(),
                "guidance",
            )
            .await
            .unwrap();
        let id = first_id.get_or_insert(receipt.id.clone());
        assert_eq!(&receipt.id, id);
        let saved = operations
            .read_for_owner(&owner.caller.subject, id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            saved.input.managed_agent_instructions.as_deref(),
            Some(guidance::admission_instructions(false, true))
        );
        assert_eq!(
            serde_json::to_vec(&saved.input.request).unwrap(),
            serde_json::to_vec(&request).unwrap()
        );
        if !enabled {
            let fresh = service
                .create(&owner.caller, Some(&owner), None, request.clone(), "fresh")
                .await
                .unwrap();
            assert_ne!(&fresh.id, id);
            let saved = operations
                .read_for_owner(&owner.caller.subject, &fresh.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                saved.input.managed_agent_instructions.as_deref(),
                Some(guidance::managed_v3())
            );
        }
    }
    db.drop().await.unwrap();
}
