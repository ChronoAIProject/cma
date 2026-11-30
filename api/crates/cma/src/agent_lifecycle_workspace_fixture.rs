use super::*;
use layer2_core::profiles::{SandboxProfileSnapshot, WorkspaceLocation, WorkspaceProfileSnapshot};
use layer2_core::resource_access::{CredentialContext, CredentialSource, ResourceActor};
use layer2_core::sandbox::store::{InMemorySandboxStore, SandboxStore, WorkspaceStore};
use layer2_core::sandbox::*;
use layer2_core::{RuntimeCapabilities, RuntimeCapability, ServiceId};

const NOW: &str = "2026-10-13T00:00:00Z";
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

pub(super) fn facade_with_resolver(
    store: Arc<InMemorySandboxStore>,
    profiles: Arc<crate::store::MongoProfileStore>,
    operations: Arc<MongoAgentLifecycleStore>,
    limit: u16,
    credentials: impl layer2_core::sandbox::SandboxCredentialPrerequisite + 'static,
    resolver: Arc<dyn ImageResolver>,
) -> Arc<InlineAgentLifecycle> {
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
        Arc::new([] as [String; 0]),
        operations,
        None,
        None,
    )
}

pub(in crate::agent_lifecycle) async fn seed(store: &InMemorySandboxStore) -> Workspace {
    let sandbox = Sandbox {
        id: SandboxId("sbx_existing".into()),
        owner: SubjectId::new("owner"),
        name: "Existing".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_existing".into()),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1000,
                memory_mib: 1024,
                nyxid_services: vec![
                    ServiceId::new("github"),
                    ServiceId::new("chrono-llm-public"),
                    ServiceId::new("ornn-api"),
                ],
                agent_provider: AgentProvider::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 4,
                max_agents_per_workspace: 4,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: vec![],
            service_scope: None,
            reaches: vec![
                ServiceId::new("github"),
                ServiceId::new("chrono-llm-public"),
                ServiceId::new("ornn-api"),
            ],
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::new(SandboxWorkStep::None, NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    };
    store.create_sandbox(sandbox.clone()).await.unwrap();
    let workspace = Workspace {
        id: WorkspaceId("wk_existing".into()),
        sandbox_id: sandbox.id,
        owner: sandbox.owner,
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_existing".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(WorkspaceWorkStep::None, NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    };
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
