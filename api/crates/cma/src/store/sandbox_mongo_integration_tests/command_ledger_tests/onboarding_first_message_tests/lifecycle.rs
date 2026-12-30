use super::*;
use crate::agent_lifecycle::{InlineAgentLifecycle, RetiredImageResolver};
use crate::auth::{attach_subject, AuthMode, AuthState};
use crate::projections::{AgentProjectionServices, UnavailableSandboxResources};
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    middleware, Router,
};
use layer2_core::profiles::ProfileCapacityBounds;
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::sandbox::{
    desktop_creation::DesktopCreationService, AgentRuntimeConnection, AgentRuntimeError,
    AgentRuntimeRegistry, AgentRuntimeTarget, FixedSandboxCredentialPrerequisite, SandboxPolicy,
    SandboxService, WorkspaceService,
};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::{HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore};
use serde_json::{json, Value};
use tower::ServiceExt;

const FIRST_TASK: &str = "Inspect the project before changing it.";
const CREATION_KEY: &str = "onboarding-first-task";

struct NoRuntime;

#[async_trait::async_trait]
impl AgentRuntimeRegistry for NoRuntime {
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

struct DormantHomes;

#[async_trait::async_trait]
impl HomeVolumeStore for DormantHomes {
    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(Vec::new())
    }

    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        panic!("lifecycle admission does not allocate a home")
    }

    async fn verify(&self, _: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        panic!("lifecycle admission does not verify a home")
    }

    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("lifecycle admission does not remove a home")
    }
}

struct LifecycleHarness {
    db: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    lifecycle: Arc<InlineAgentLifecycle>,
    operations: Arc<crate::store::MongoAgentLifecycleStore>,
    app: Router,
}

impl LifecycleHarness {
    async fn open(db: &mongodb::Database, legacy_flag: Option<&str>) -> Self {
        let flags: Vec<_> = legacy_flag
            .map(|value| ("CHRONO_ONBOARDING_COMMAND_ADMISSION_ENABLED", value))
            .into_iter()
            .collect();
        let config = crate::config::test_fixture::configured(&flags).unwrap();
        let store = Arc::new(
            MongoSandboxStore::open(db.client(), db.name())
                .await
                .unwrap(),
        );
        store.install_sandbox_admission_routing_fixture().unwrap();
        let operations = Arc::new(
            crate::store::MongoAgentLifecycleStore::open(db)
                .await
                .unwrap(),
        );
        let profiles = Arc::new(
            MongoProfileStore::open(db.client(), db.name())
                .await
                .unwrap(),
        );
        let page = layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap();
        let services = AgentProjectionServices::new(
            page.clone(),
            store.clone(),
            profiles.clone(),
            Arc::new(NoRuntime),
            Arc::new(UnavailableSandboxResources),
            RuntimeCapabilities::new([
                RuntimeCapability::Conversation,
                RuntimeCapability::Interrupt,
            ]),
        );
        let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let image = format!("registry.example/desktop@sha256:{}", "d".repeat(64));
        let desktop = DesktopCreationService::new(
            Arc::new(adapter.with_home_volumes(Arc::new(DormantHomes))),
            image.clone(),
            Some(image),
        )
        .unwrap();
        let lifecycle = InlineAgentLifecycle::new(
            SandboxService::new(
                store.clone(),
                profiles.clone(),
                SandboxPolicy::default(),
                Arc::new(FixedSandboxCredentialPrerequisite::Ready),
            ),
            WorkspaceService::new(store.clone(), profiles.clone()),
            services.agents(),
            store.clone(),
            page,
            profiles,
            Arc::new(RetiredImageResolver),
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8000,
                min_memory_mib: 128,
                max_memory_mib: 16384,
            },
            config.agent_manager_sandbox_capacity,
            None,
            Arc::new(PublicValueTestScanner([])),
            operations.clone(),
            None,
            Some(desktop),
        )
        .with_task_experience(Arc::new(
            serde_json::from_value(json!({
                "mode":"accounts", "accounts":["owner"],
                "capabilities":["task_home_admission","desktop_enable"]
            }))
            .unwrap(),
        ));
        let records = Arc::new(
            crate::store::MongoOperationStore::open_for_test(db.client(), db.name())
                .await
                .unwrap(),
        );
        let app = authenticated(
            services
                .with_lifecycle(lifecycle.clone())
                .with_lifecycle_operations(lifecycle.clone())
                .router(records),
        );
        Self {
            db: db.clone(),
            store,
            lifecycle,
            operations,
            app,
        }
    }

    async fn accept(&self, body: &Value) -> String {
        let response = call(
            &self.app,
            Method::POST,
            "/api/v1/agents",
            Some(body),
            StatusCode::ACCEPTED,
        )
        .await;
        response["id"].as_str().unwrap().to_owned()
    }

    async fn parent_ready(&self, agent: &Agent) {
        let mut sandbox = self
            .store
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let now = layer2_core::now_rfc3339();
        let previous = sandbox.revision;
        // Publish the runtime boundary after the worker reserves the exact
        // profile Workspace and attaches the first message to its new Agent.
        sandbox.runtime = Some(layer2_core::sandbox::RuntimeBinding {
            boot_id: None,
            runtime_id: "fixture-runtime".into(),
            runtime_version: sandbox
                .profile
                .content
                .runtime_image
                .clone()
                .unwrap_or_else(|| "fixture-image".into()),
            provision_generation: Some(1),
            bound_at: now.clone(),
        });
        sandbox.lifecycle.runtime_generation_high_water = 1;
        fixture::bind_fixture_runtime(&mut sandbox);
        assert_eq!(sandbox.status, SandboxStatus::Provisioning);
        sandbox.revision = previous.checked_add(1).unwrap();
        sandbox.updated_at.clone_from(&now);
        self.store
            .save_sandbox(previous, sandbox.clone())
            .await
            .unwrap();
        // Create owns the first Workspace until publication. A separate
        // Workspace worker cannot claim this reserved profile child.
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use layer2_core::sandbox::store::WorkspaceStore;
        use layer2_core::sandbox::WorkspaceStatus;
        let mut workspace = self
            .store
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let mut session = self.db.client().start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let parent = self
            .store
            .sandboxes
            .find_one(doc! {"_id": sandbox.id.as_str()})
            .session(&mut session)
            .await
            .unwrap()
            .unwrap();
        assert!(MongoSandboxStore::create_owns_workspace(
            &parent, &workspace
        ));
        workspace.record_resolved_commit("a".repeat(40)).unwrap();
        workspace
            .transition(WorkspaceStatus::Ready, now.clone(), None)
            .unwrap();
        self.store
            .publish_cold_workspace(&mut session, &parent, &workspace)
            .await
            .unwrap();
        assert!(matches!(
            commit_transaction(&mut session).await,
            CommitOutcome::Committed
        ));
        let previous = sandbox.revision;
        sandbox
            .transition(SandboxStatus::Active, now, None)
            .unwrap();
        self.store.save_sandbox(previous, sandbox).await.unwrap();
    }

    async fn await_field(&self, id: &str, field: &str) -> String {
        let path = format!("/api/v1/agent-lifecycle/{id}");
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let operation = call(&self.app, Method::GET, &path, None, StatusCode::OK).await;
                assert_ne!(operation["status"], "failed", "{operation}");
                if let Some(value) = operation[field].as_str() {
                    return value.to_owned();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("worker did not publish the lifecycle phase")
    }

    async fn worker(&self, id: &str) -> tokio::task::JoinHandle<()> {
        // Model a lost worker claim without using the full lease duration.
        let claim = self.operations.claim(id).await.unwrap().unwrap();
        assert!(claim.input.actor.is_some());
        self.db
            .collection::<mongodb::bson::Document>("agent_lifecycle_operations")
            .update_one(
                doc! {"_id":id},
                doc! {"$set":{"lease_expires_at":mongodb::bson::DateTime::from_millis(0)}},
            )
            .await
            .unwrap();
        let lifecycle = self.lifecycle.clone();
        let id = id.to_owned();
        tokio::spawn(async move { lifecycle.recover_lifecycle_for_test(&id).await })
    }
}

fn authenticated(router: Router) -> Router {
    router.layer(middleware::from_fn_with_state(
        AuthState::in_memory(
            crate::auth::http_projection::PROJECTION,
            AuthMode::Trusted {
                subject: "owner".into(),
            },
            None,
        ),
        attach_subject,
    ))
}

async fn call(
    router: &Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
    expected: StatusCode,
) -> Value {
    let mut request = Request::builder().method(method).uri(path);
    if body.is_some() {
        request = request
            .header("content-type", "application/json")
            .header("idempotency-key", CREATION_KEY);
    }
    let response = router
        .clone()
        .oneshot(
            request
                .body(body.map_or_else(Body::empty, |json| Body::from(json.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

#[path = "lifecycle_refusals.rs"]
mod refusals;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn inline_onboarding_http_recovers_bound_first_turn() {
    for flag in [Some("false"), Some("true")] {
        for desktop in [false, true] {
            Box::pin(bound_first_turn(
                flag,
                desktop,
                false,
                false,
                FirstMessagePurpose::Task,
            ))
            .await;
            Box::pin(bound_first_turn(
                flag,
                desktop,
                false,
                true,
                FirstMessagePurpose::Task,
            ))
            .await;
        }
        Box::pin(bound_first_turn(
            flag,
            false,
            false,
            true,
            FirstMessagePurpose::Setup,
        ))
        .await;
    }
    Box::pin(bound_first_turn(
        None,
        false,
        true,
        false,
        FirstMessagePurpose::Task,
    ))
    .await;
}

async fn bound_first_turn(
    legacy_flag: Option<&str>,
    desktop: bool,
    lose_ack: bool,
    cancel: bool,
    purpose: FirstMessagePurpose,
) {
    let (client, name) = database("inline_onboarding").await;
    let db = client.database(&name);
    crate::store::migrations::prepare_bindings_for_test(&db).await;
    let mut request = json!({ "name":"Inspect source", "desktop":desktop });
    if purpose == FirstMessagePurpose::Task {
        request["initial_message"] = json!(FIRST_TASK);
    }
    let writer = LifecycleHarness::open(&db, legacy_flag).await;
    let slots = writer.lifecycle.hold_worker_slots().await;
    let id = writer.accept(&request).await;
    let owner = SubjectId::new("owner");
    let admitted = writer
        .operations
        .read_for_owner(&owner, &id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        admitted.input.actor,
        Some(ResourceActor::Api {
            subject: owner.clone(),
            delegation_id: None
        }),
    );
    let expected_text = match purpose {
        FirstMessagePurpose::Task => {
            assert_eq!(
                admitted.input.request.initial_message.as_deref(),
                Some(FIRST_TASK)
            );
            FIRST_TASK
        }
        FirstMessagePurpose::Setup => {
            assert!(admitted.input.request.initial_message.is_none());
            admitted.input.setup_message.as_deref().unwrap()
        }
    };
    assert_eq!(admitted.status, "queued");
    drop(writer);
    drop(slots);

    let recovered = LifecycleHarness::open(&db, legacy_flag).await;
    let slots = recovered.lifecycle.hold_worker_slots().await;
    let worker = recovered.worker(&id).await;
    let agent_id = AgentId(recovered.await_field(&id, "agent_id").await);
    let agent = recovered.store.get_agent(&agent_id).await.unwrap().unwrap();
    recovered.parent_ready(&agent).await;
    let first = agent.conversation.first_message.as_ref().unwrap();
    assert_eq!(first.text, expected_text);
    assert_eq!(first.purpose, Some(purpose));
    assert_eq!(first.desktop, desktop);
    let binding = first.common_binding.as_ref().unwrap();
    assert_eq!(
        Some(&binding.receipt().envelope.actor),
        admitted.input.actor.as_ref()
    );
    let expected = binding.receipt().clone();
    assert_eq!(recovered.accept(&request).await, id);

    // Dispatch reads the durable binding from a fresh store.
    let f = Fixture::from_agent(client, name, agent, lose_ack).await;
    tokio::time::timeout(Duration::from_secs(10), worker)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(f.source.receipt, expected);
    assert_eq!(
        db.collection::<mongodb::bson::Document>("trigger_first_message_bindings")
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    let completed = recovered
        .operations
        .read_for_owner(&owner, &id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(completed.status, "succeeded");
    assert_eq!(completed.attempts, 2);
    assert_eq!(completed.agent_id.as_deref(), Some(agent_id.as_str()));
    drop(slots);
    let mut assembly = AgentMessageAssembly::default();
    f.start(&mut assembly).await;

    let access = Arc::new(ResourceAccessService::new(
        f.store.clone(),
        Arc::new(Authority),
    ));
    let reads = layer2_core::sandbox::AgentReadService::new(
        f.store.clone(),
        Arc::new(UnavailableSandboxResources),
    )
    .with_resource_access(access);
    let app = authenticated(layer1_public::agent_v2::router(
        layer1_public::agent_v2::AgentV2State::new(reads, f.service.clone()),
    ));
    let page = call(
        &app,
        Method::GET,
        &format!("/api/v2/agents/{agent_id}/events/snapshot"),
        None,
        StatusCode::OK,
    )
    .await;
    let starts: Vec<_> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"]["type"] == "turn_started")
        .collect();
    assert_eq!(starts.len(), 1);
    let public_binding = &starts[0]["response_binding"];
    assert_eq!(
        public_binding["command_id"],
        expected.envelope.command_id.as_str()
    );
    assert_eq!(
        public_binding["response_id"],
        expected.response_id.as_ref().unwrap().as_str()
    );
    assert_eq!(public_binding["turn_sequence"], starts[0]["sequence"]);
    assert!(f.observe().await.target_active);
    if cancel {
        stop_bound_turn(&f, &mut assembly).await;
    } else {
        f.update(
            &mut assembly,
            ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
        )
        .await;
        assert_eq!(
            f.observe().await.response.status,
            AgentResponseStatus::Completed
        );
        assert_eq!(f.sends.load(Ordering::SeqCst), 1);
    }
    f.close().await;
}
