//! Production relay and file handlers on two independent Mongo-backed managers.
use super::*;
use crate::store::{agent_ownership::MongoAgentOwnership, MongoSandboxStore};
use layer2_core::{
    resource_access::ResourceAccessService,
    sandbox::{
        agent_filesystem::AgentFileService,
        store::{SandboxStore, WorkspaceStore, WorktreeStore},
        Agent, AgentReadService, RuntimeBinding, Sandbox, SandboxResourceReadError,
        SandboxResourceReader, SandboxResourceReading,
    },
};
use mongodb::{Client, Database};
use runtime::{Files, FILE_BYTES, FILE_NAME, FILE_PATH, HANDLE, SANDBOX};
use serde_json::Value;
use std::sync::{
    atomic::{AtomicUsize, Ordering::SeqCst},
    Mutex,
};

#[path = "file_handoff/home.rs"]
mod home;
#[path = "file_handoff/owner_admission.rs"]
mod owner_admission;
#[path = "file_handoff/preview.rs"]
mod preview;
#[path = "file_handoff/runtime.rs"]
mod runtime;
#[path = "file_handoff/traces.rs"]
mod traces;
#[path = "file_handoff/withdrawal.rs"]
mod withdrawal;
#[path = "file_handoff/writes.rs"]
mod writes;

struct NoResources;

#[async_trait::async_trait]
impl SandboxResourceReader for NoResources {
    async fn sandbox_resources(
        &self,
        _: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        panic!("the file routes do not sample runtime resources");
    }
}

async fn resources(admin: &Client, name: &str) -> Agent {
    let store = MongoSandboxStore::open(admin, name).await.unwrap();
    let (mut sandbox, agent) =
        crate::store::sandbox_maintenance::mongo_integration_tests::fixture(&store, SANDBOX).await;
    sandbox.lifecycle.home = Some(Box::new(home::native_home(&sandbox.id)));
    sandbox.runtime = Some(RuntimeBinding {
        runtime_id: HANDLE.into(),
        runtime_version: "fixture".into(),
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(1),
        bound_at: sandbox.created_at.clone(),
    });
    sandbox.revision += 1;
    store
        .save_sandbox(sandbox.revision - 1, sandbox)
        .await
        .unwrap();
    store
        .create_workspace(crate::auth::test_resources::workspace(
            agent.workspace_id.as_str(),
            agent.sandbox_id.as_str(),
            agent.owner.as_str(),
        ))
        .await
        .unwrap();
    store
        .create_worktree(crate::auth::test_resources::worktree(
            agent.worktree_id.as_str(),
            agent.workspace_id.as_str(),
            agent.sandbox_id.as_str(),
            agent.id.as_str(),
            agent.owner.as_str(),
        ))
        .await
        .unwrap();
    agent
}

#[derive(Clone, Copy, Default)]
enum PeerReply {
    #[default]
    Production,
    Legacy,
    Busy,
    DependencyUnavailable,
    UncertainWrite,
}

#[derive(Default)]
struct PeerProbe {
    mode: Mutex<PeerReply>,
    requests: AtomicUsize,
    writes: AtomicUsize,
    pause_write_refusal: std::sync::atomic::AtomicBool,
    write_refused: tokio::sync::Notify,
    resume_write_reply: tokio::sync::Notify,
}

impl PeerProbe {
    async fn route(
        &self,
        request: axum::extract::Request,
        next: axum::middleware::Next,
    ) -> axum::response::Response {
        if !request.headers().contains_key(PROOF) {
            return next.run(request).await;
        }
        self.requests.fetch_add(1, SeqCst);
        let mode = *self.mode.lock().unwrap();
        match mode {
            PeerReply::Production => {
                let response = next.run(request).await;
                if response
                    .headers()
                    .contains_key(file_write::NOT_ENTERED_HEADER)
                    && self.pause_write_refusal.swap(false, SeqCst)
                {
                    self.write_refused.notify_one();
                    self.resume_write_reply.notified().await;
                }
                response
            }
            PeerReply::Legacy => {
                let mut response = next.run(request).await;
                response.headers_mut().remove(file_read::HANDOFF_HEADER);
                response
            }
            PeerReply::Busy => {
                (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "7")]).into_response()
            }
            PeerReply::DependencyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                axum::Json(serde_json::json!({"code": "file_unavailable"})),
            )
                .into_response(),
            PeerReply::UncertainWrite => {
                assert_eq!(request.method(), Method::POST);
                self.writes.fetch_add(1, SeqCst);
                // Even a peer that erroneously marks an ambiguous write must
                // not cause the ingress to replay that mutation.
                file_read::refusal(
                    None,
                    Refusal::AuthorityChanged(AuthorityCheck::ExecutionGuard),
                )
            }
        }
    }
}

struct Replica {
    instance: Instance,
    runtime: Arc<Files>,
    probe: Arc<PeerProbe>,
    admission: crate::startup::Admission,
    relay_log: traces::RelayLog,
}

impl Replica {
    async fn bind(
        uri: &str,
        db: &Database,
        agent: &Agent,
        index: usize,
        write_contents: Option<Arc<Mutex<Vec<u8>>>>,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let client = Client::with_uri_str(uri).await.unwrap();
        let store = Arc::new(MongoSandboxStore::open(&client, db.name()).await.unwrap());
        let ownership = Arc::new(MongoAgentOwnership::open(&client, db.name()).await.unwrap());
        let coordinator = OwnershipCoordinator::register(
            ownership,
            Member {
                instance_id: format!("file-fixture-{index}"),
                protocol: PROTOCOL_VERSION,
                relay_address: address.clone(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 16,
            },
        )
        .await
        .unwrap();
        let updates = DurableAgentUpdateRecorder::new(store.clone());
        let relay = Relay::new(
            coordinator.clone(),
            &updates,
            ring::hmac::Key::new(ring::hmac::HMAC_SHA256, b"synthetic-file-handoff-key"),
        )
        .unwrap();
        let auth = crate::auth::AuthState::in_memory(
            crate::auth::http_projection::PROJECTION,
            crate::auth::AuthMode::Trusted {
                subject: agent.owner.to_string(),
            },
            None,
        );
        let access = Arc::new(ResourceAccessService::new(store.clone(), auth.clone()));
        let reads = AgentReadService::new(store, Arc::new(NoResources))
            .with_resource_access(access.clone());
        if write_contents.is_some() {
            relay.enable_file_write_handoff();
        }
        let runtime = Arc::new(Files::with_write_contents(write_contents));
        relay
            .install_public_access(PublicAccess::new(
                auth.clone(),
                reads,
                access.clone(),
                runtime.clone(),
            ))
            .unwrap();
        let router = layer1_public::rest::agent_filesystem_router(AgentFileService::new(
            access,
            runtime.clone(),
        ))
        .layer(axum::middleware::from_fn_with_state(
            crate::expensive_reads::ReadBudget::new(true),
            crate::expensive_reads::enforce,
        ));
        let probe = Arc::new(PeerProbe::default());
        let observed_peer = probe.clone();
        let router = relay
            .authenticated_routes(router, auth)
            .layer(axum::middleware::from_fn(move |request, next| {
                let probe = observed_peer.clone();
                async move { probe.route(request, next).await }
            }));
        let admission = crate::startup::Admission::new();
        assert!(admission.open());
        let relay_log = traces::RelayLog::default();
        let router = relay_log
            .observe(admission.wrap(crate::with_request_context(router), Some(relay.clone())));
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            instance: Instance {
                coordinator,
                relay,
                updates,
                address,
                server,
            },
            runtime,
            probe,
            admission,
            relay_log,
        }
    }
}

const ROUTES: [(&str, &str); 3] = [
    ("tree", "cma"),
    ("content", FILE_PATH),
    ("download", FILE_PATH),
];

async fn reads(peer: &Replica, id: &AgentId, phase: &str) -> Vec<(StatusCode, axum::body::Bytes)> {
    let mut results = Vec::with_capacity(ROUTES.len());
    let http = client();
    for (route, path) in ROUTES {
        let started = std::time::Instant::now();
        let response = http
            .get(format!(
                "{}/api/v1/agents/{id}/files/{route}",
                peer.instance.address
            ))
            .query(&[("path", path)])
            .send()
            .await
            .unwrap();
        assert!(!response.headers().contains_key(file_read::HANDOFF_HEADER));
        let status = response.status();
        let body = response.bytes().await.unwrap();
        let code = (!status.is_success())
            .then(|| serde_json::from_slice::<Value>(&body).unwrap()["code"].clone());
        println!(
            "file_handoff phase={phase} route={route} status={} code={code:?} elapsed_ms={}",
            status.as_u16(),
            started.elapsed().as_millis()
        );
        results.push((status, body));
    }
    results
}

fn assert_reads(results: &[(StatusCode, axum::body::Bytes)]) {
    for ((route, _), (status, _)) in ROUTES.iter().zip(results) {
        assert_eq!(*status, StatusCode::OK, "{route}");
    }
    let tree: Value = serde_json::from_slice(&results[0].1).unwrap();
    assert_eq!(tree["entries"][0]["name"], FILE_NAME);
    assert_eq!(tree["entries"][0]["sha256"], runtime::digest());
    let preview: Value = serde_json::from_slice(&results[1].1).unwrap();
    assert_eq!(preview["sha256"], runtime::digest());
    use base64::Engine as _;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(preview["content_base64"].as_str().unwrap())
        .unwrap();
    assert_eq!(decoded, FILE_BYTES);
    assert_eq!(results[2].1.as_ref(), FILE_BYTES);
}
