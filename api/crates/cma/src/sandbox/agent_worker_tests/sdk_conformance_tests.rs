use std::io::Write as _;

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::Response,
    routing::post,
    Router,
};
use layer2_core::profiles::{
    store::InMemoryProfileStore, AgentProfile, AgentProfileRef, AgentProfileStore,
    ProfileVisibility, SandboxProfileRef, WorkspaceProfileRef,
};
use layer2_core::sandbox::store::PageRequest;
use layer2_core::sandbox::{AgentContextService, SandboxPolicy, SandboxService, WorkspaceService};
use layer2_core::{Authorization, Capability, PlatformDefaults};
use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::*;
use crate::projections::{AgentProjectionServices, UnavailableSandboxResources};

mod approval_tests;
mod binding_tests;
mod bootstrap_tests;
pub(super) use bootstrap_tests::ScopedBootstrap;
mod cancellation_tests;
mod cross_interface_tests;
mod mongo_tests;
mod receiver_handoff_tests;
mod retained_context_tests;
mod runtime_tests;
mod setup_output_recovery_tests;
mod task_home_tests;
mod terminal_failure_tests;
mod v2_tests;

const TEST_BEARER: &str = "Bearer local-sdk-conformance";

#[tokio::test]
#[ignore = "runs a loopback-only fixture for the official Responses SDK scripts"]
async fn official_responses_sdk_server() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("layer1_public::responses::v2=debug")
        .try_init();
    let port = std::env::var("CMA_SDK_SERVER_PORT")
        .map(|value| value.parse::<u16>().expect("CMA_SDK_SERVER_PORT is a port"))
        .unwrap_or(0);
    let server = start_server(port).await;
    println!("CMA_SDK_BASE_URL={}", server.base_url);
    std::io::stdout().flush().unwrap();
    server.task.await.unwrap();
}

#[tokio::test]
async fn official_sdk_fixture_uses_real_context_operations_and_live_recording() {
    let server = start_server(0).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    assert_eq!(
        client
            .post(format!("{}/conversations", server.base_url))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let conversation: Value = client
        .post(format!("{}/conversations", server.base_url))
        .header("authorization", TEST_BEARER)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = conversation["id"].as_str().unwrap();
    assert!(id.starts_with("agt_"));
    let response = client
        .post(format!("{}/responses", server.base_url))
        .header("authorization", TEST_BEARER)
        .json(&json!({"conversation": id, "input": "sdk-raw-with-tools", "stream": true}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let response = response.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{response}");
    for expected in [
        "response.created",
        "response.reasoning_summary_text.delta",
        "Checking the proof",
        "response.cma_chat.tool_activity",
        "Hello from CMA",
        "response.completed",
    ] {
        assert!(
            response.contains(expected),
            "missing {expected}: {response}"
        );
    }
    let conflict = client
        .post(format!("{}/responses", server.base_url))
        .header("authorization", TEST_BEARER)
        .json(&json!({"conversation": id, "input": "Must not fork", "stream": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    let items: Value = client
        .get(format!("{}/conversations/{id}/items", server.base_url))
        .header("authorization", TEST_BEARER)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!items.to_string().contains("Checking the proof"));
    assert!(items.to_string().contains("Hello from CMA"));
    client
        .post(server.shutdown_url())
        .header("authorization", TEST_BEARER)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    server.task.await.unwrap();
}

struct TestServer {
    base_url: String,
    task: JoinHandle<()>,
}

impl TestServer {
    fn shutdown_url(&self) -> String {
        format!(
            "{}/__sdk/shutdown",
            self.base_url.strip_suffix("/api/v1").unwrap()
        )
    }
}

async fn start_server(port: u16) -> TestServer {
    let harness = Arc::new(Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await);
    let (router, command_worker) = conversation_router(&harness).await;
    let (shutdown, receiver) = oneshot::channel();
    let shutdown = Arc::new(Mutex::new(Some(shutdown)));
    let router = router
        .route(
            "/__sdk/shutdown",
            post(move || {
                let shutdown = shutdown.clone();
                async move {
                    if let Some(sender) = shutdown.lock().unwrap().take() {
                        let _ = sender.send(());
                    }
                    StatusCode::OK
                }
            }),
        )
        .layer(middleware::from_fn_with_state(
            harness.workspace.owner.clone(),
            authenticate,
        ));
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let base_url = format!("http://{}/api/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let mut driver = tokio::spawn(drive_agent_readiness(harness));
        let (command_shutdown, command_receiver) = tokio::sync::watch::channel(false);
        let commands =
            crate::commands::CommandScheduler::new(command_worker).spawn(command_receiver);
        let server = axum::serve(listener, router).with_graceful_shutdown(async {
            let _ = receiver.await;
        });
        tokio::select! {
            result = server => result.unwrap(),
            result = &mut driver => panic!("SDK fixture worker stopped: {result:?}"),
            _ = tokio::time::sleep(Duration::from_secs(600)) => {},
        }
        let _ = command_shutdown.send(true);
        commands.await.unwrap();
        driver.abort();
        let _ = driver.await;
    });
    TestServer { base_url, task }
}

async fn authenticate(
    axum::extract::State(owner): axum::extract::State<SubjectId>,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        != Some(TEST_BEARER)
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(owner.clone()));
    request.extensions_mut().insert(v2_tests::context(&owner));
    request
        .extensions_mut()
        .insert(layer1_public::DelegatedCredential::new(
            "local-sdk-conformance".into(),
        ));
    request
        .extensions_mut()
        .insert(Authorization::new([Capability::UseOwnSandboxes]));
    Ok(next.run(request).await)
}

async fn conversation_router(
    harness: &Harness,
) -> (
    Router,
    Arc<cma_conversation_service::agent_command_worker::AgentCommandWorker>,
) {
    conversation_router_with_probe(harness, None, "official-sdk-command-worker").await
}

pub(super) async fn command_worker_for_startup<S: FixtureStore>(
    harness: &Harness<S>,
    holder: &str,
) -> Arc<cma_conversation_service::agent_command_worker::AgentCommandWorker> {
    let (_, context) = projection_components(harness, None).await;
    v2_tests::command_worker_for_live_registry(harness, context, holder)
}

pub(in crate::sandbox) fn command_worker_for_retained_startup(
    store: Arc<crate::store::MongoSandboxStore>,
    registry: Arc<LiveAgentRegistry>,
    sandbox: &Sandbox,
    workspace: &Workspace,
    agent: &Agent,
    holder: &str,
) -> Arc<cma_conversation_service::agent_command_worker::AgentCommandWorker> {
    use cma_conversation_service::agent_command_worker::AgentCommandWorker;
    use layer2_core::resource_access::ResourceAccessService;
    use layer2_core::sandbox::{AgentService, FixedSandboxCredentialPrerequisite};

    let profiles = Arc::new(InMemoryProfileStore::default());
    let defaults = PlatformDefaults {
        sandbox_profile: SandboxProfileRef::new(
            sandbox.profile.id.clone(),
            sandbox.profile.revision,
        ),
        workspace_profile: WorkspaceProfileRef::new(
            workspace.profile.id.clone(),
            workspace.profile.revision,
        ),
        agent_profile: AgentProfileRef::new(agent.profile.id.clone(), agent.profile.revision),
    };
    let context = AgentContextService::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles.clone()),
        AgentService::new(
            store.clone(),
            profiles.clone(),
            registry.clone(),
            agent.capabilities.clone(),
        ),
        profiles,
        Arc::new(defaults),
    );
    let authority = Arc::new(v2_tests::Authority(agent.owner.clone()));
    let operations = AgentOperationService::new(store.clone(), registry);
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    AgentCommandWorker::new(
        store.clone(),
        Arc::new(crate::commands::ResourceCommandExecution {
            source_guard: None,
            authority,
            access,
            store,
            operations,
            context,
        }),
        holder.into(),
    )
    .unwrap()
}

async fn conversation_router_with_probe<S: FixtureStore>(
    harness: &Harness<S>,
    probe: Option<Arc<runtime_tests::RuntimeProbe>>,
    worker_holder: &str,
) -> (
    Router,
    Arc<cma_conversation_service::agent_command_worker::AgentCommandWorker>,
) {
    let (services, context) = projection_components(harness, probe).await;
    v2_tests::compose(harness, services, context, worker_holder)
}
pub(super) async fn startup_projection_components<S: FixtureStore>(
    harness: &Harness<S>,
) -> (AgentProjectionServices, Arc<AgentContextService>) {
    projection_components(harness, None).await
}

async fn projection_components<S: FixtureStore>(
    harness: &Harness<S>,
    probe: Option<Arc<runtime_tests::RuntimeProbe>>,
) -> (AgentProjectionServices, Arc<AgentContextService>) {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let snapshot = agent_profile(Vec::new());
    let stamp = rfc3339_at(harness.now);
    profiles
        .create_agent_profile(AgentProfile {
            internal: false,
            id: snapshot.id.clone(),
            owner: harness.workspace.owner.clone(),
            name: "SDK conformance".into(),
            description: String::new(),
            visibility: ProfileVisibility::Private,
            forked_from: None,
            uses_count: 0,
            draft: snapshot.content,
            draft_version: 1,
            created_at: stamp.clone(),
            updated_at: stamp.clone(),
            retired_at: None,
        })
        .await
        .unwrap();
    profiles
        .publish_agent_profile(&snapshot.id, 1, stamp)
        .await
        .unwrap();
    let sandbox = harness
        .store
        .get_sandbox(&harness.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let defaults = PlatformDefaults {
        sandbox_profile: SandboxProfileRef::new(sandbox.profile.id, sandbox.profile.revision),
        workspace_profile: WorkspaceProfileRef::new(
            harness.workspace.profile.id.clone(),
            harness.workspace.profile.revision,
        ),
        agent_profile: AgentProfileRef::new(snapshot.id, 1),
    };
    let registry = match probe {
        Some(probe) => runtime_tests::SdkRegistry::with_probe(
            harness.registry.clone(),
            harness.updates.clone(),
            Some(probe),
        ),
        None => runtime_tests::SdkRegistry::new(harness.registry.clone(), harness.updates.clone()),
    };
    let services = AgentProjectionServices::new(
        layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
        harness.store.clone(),
        profiles.clone(),
        registry,
        Arc::new(UnavailableSandboxResources),
        RuntimeCapabilities::new([RuntimeCapability::Conversation]),
    );
    let context = AgentContextService::new(
        SandboxService::new(
            harness.store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(harness.store.clone(), profiles.clone()),
        services.agents(),
        profiles,
        Arc::new(defaults),
    );
    (services, context)
}

async fn ready_sdk_agent(key: &str) -> (Harness, Agent) {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let admitted = harness.admit(key, vec![]).await;
    let claim = super::startup_scheduling_tests::claim_memory_startup(&harness, &admitted).await;
    publish_sdk_startup(&harness, claim).await;
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.operation_lease().is_none());
    (harness, ready)
}

async fn drive_agent_readiness(harness: Arc<Harness>) {
    use super::startup_scheduling_tests::try_claim_memory_startup;

    loop {
        let agents = harness
            .store
            .list_agents(&harness.workspace.owner, &PageRequest::default())
            .await
            .unwrap();
        assert!(agents.next.is_none(), "SDK fixture exceeded one owner page");
        for agent in agents.items {
            let Some(claim) = try_claim_memory_startup(&harness, &agent).await else {
                continue;
            };
            publish_sdk_startup(&harness, claim).await;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn publish_sdk_startup(
    harness: &Harness,
    claim: layer2_core::sandbox::store::AgentStartupClaim,
) {
    use layer2_core::sandbox::store::AgentStartupPublication;
    use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
    use layer3_adapter::{AgentOpenRequest, ConversationId};

    use super::startup_scheduling_tests::memory_startup_receipt;

    let proof = memory_startup_receipt(harness, &claim).await;
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &rfc3339_at(SystemTime::now()))
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let options = crate::sandbox::runtime_options(&claim.agent, &claim.sandbox, &claim.worktree);
    let binding = claim.sandbox.runtime.as_ref().unwrap();
    let identity = HostedAttachmentIdentity {
        runtime: harness.runtime.clone(),
        slot: options.slot.clone(),
        authority_fence: proof.authority_fence,
        boot_id: binding.boot_id.clone().unwrap(),
        rt_op_id: proof.effect_key.clone(),
        conversation_id: ConversationId::new(proof.conversation_id.as_str()),
        stream_id: None,
    };
    let request = AgentOpenRequest::new(
        &proof.effect_key,
        options,
        Some(proof.conversation_id.clone()),
    );
    let (updates, receive) = mpsc::channel(256);
    let channel = with_hosted_attachment_identity(
        identity,
        harness.adapter.reconnect_agent(
            &harness.runtime,
            proof.authority_fence,
            &request,
            (&request.options).into(),
            &proof.conversation_id,
            updates,
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        channel.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    let attachment = harness
        .registry
        .attach(
            claim.agent.id,
            proof.conversation_id,
            proof.runtime_generation,
            proof.authority_fence,
            claim.agent.capabilities,
            channel.input,
            receive,
            harness.updates.clone(),
        )
        .unwrap();
    harness.registry.publish_and_activate(&attachment).unwrap();
}
