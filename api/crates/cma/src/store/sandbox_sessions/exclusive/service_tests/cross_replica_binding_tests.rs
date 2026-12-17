//! Separate AM transports share the same persisted Sandbox and native receiver.
use super::{fixture, router_tests::modeled_ingress, Services};
use axum::{
    extract::{
        ws::{Message, WebSocket},
        State, WebSocketUpgrade,
    },
    http::{header, HeaderMap, StatusCode},
    response::Response,
    routing::get,
    Json, Router,
};
use layer2_core::sandbox::{store::SandboxStore, Sandbox, SandboxNativePool};
use layer3_adapter::{
    agent_sandbox::{AgentSandboxClient, AgentSandboxConfig},
    codex::{CodexAdapter, CodexSandboxSpec},
    hosted::{
        AgentSandboxBackend, HostedControlTransport, HostedDeployment, NativeRuntimeTransport,
        ProviderHostedControlTransport,
    },
    HomeVolumeScope, RuntimeHandle,
};
use serde_json::{json, Value};
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

#[path = "cross_replica_control_tests.rs"]
mod controls;

#[path = "cross_replica_file_tests.rs"]
mod files;

const HANDLE: &str = "agent-sandbox:member:sandbox-uid";
const BOOT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn desktop_get_on_peer_uses_the_sandbox_bound_by_another_replica() {
    let services = Services::new(true).await;
    let id = &services.stores.request.sandbox_id;
    let mut sandbox = services.stores.left.get_sandbox(id).await.unwrap().unwrap();
    let revision = sandbox.revision;
    sandbox.revision += 1;

    let native = NativeReceiver::start(&mut sandbox).await;
    let (left, binding_transport) = native.replica();
    let digest = native.state.sandbox["metadata"]["annotations"]
        ["cma/native-runtime-request-sha256"]
        .as_str()
        .unwrap();
    binding_transport
        .bind_native_runtime(&RuntimeHandle::new(HANDLE), id.as_str(), digest)
        .await
        .unwrap();
    services
        .stores
        .left
        .save_sandbox(revision, sandbox)
        .await
        .unwrap();
    assert_eq!(
        services
            .stores
            .right
            .get_sandbox(id)
            .await
            .unwrap()
            .unwrap()
            .runtime,
        services
            .stores
            .left
            .get_sandbox(id)
            .await
            .unwrap()
            .unwrap()
            .runtime
    );
    let (right, _) = native.replica();

    let left = modeled_ingress(
        crate::composition::desktop::hydrate_service(
            fixture::service(services.stores.left.clone(), left.clone(), true),
            left,
            "fixture",
            Arc::new(services.stores.left.clone()),
        ),
        &services,
        false,
    )
    .await;
    let right = modeled_ingress(
        crate::composition::desktop::hydrate_service(
            fixture::service(services.stores.right.clone(), right.clone(), true),
            right,
            "fixture",
            Arc::new(services.stores.right.clone()),
        ),
        &services,
        false,
    )
    .await;
    let agent = &services.agents[0];
    let bound_replica = left.discovery(agent, &HeaderMap::new()).await;
    let bound_status = bound_replica.status();
    let bound_body: Value = bound_replica.json().await.unwrap();
    let bound_probes = native.state.ready_probes.load(Ordering::SeqCst);

    let peer_replica = right.discovery(agent, &HeaderMap::new()).await;
    let peer_status = peer_replica.status();
    let peer_body: Value = peer_replica.json().await.unwrap();
    let total_probes = native.state.ready_probes.load(Ordering::SeqCst);
    left.stop().await;
    right.stop().await;
    services.stores.db.drop().await.unwrap();

    assert_eq!(
        bound_status,
        StatusCode::OK,
        "replica A control: {bound_body}"
    );
    let route = format!("/api/v1/agents/{agent}/desktop/ws");
    assert_eq!(bound_body["websocket_url"], route);
    assert_eq!(bound_probes, 1);
    assert_eq!(
        peer_status,
        StatusCode::OK,
        "replica B discovery: {peer_body}"
    );
    assert_eq!(peer_body["websocket_url"], route);
    assert_eq!(
        total_probes, 2,
        "the peer must probe the same ready receiver"
    );
}

struct NativeReceiver {
    address: SocketAddr,
    deployment: HostedDeployment,
    state: Arc<ReceiverState>,
    task: tokio::task::JoinHandle<()>,
}

struct ReceiverState {
    sandbox: Value,
    claim: Value,
    volume: Value,
    pods: Value,
    boot_id: std::sync::Mutex<&'static str>,
    ready_probes: AtomicUsize,
    assignments: AtomicUsize,
    assigned: std::sync::OnceLock<layer3_adapter::runtime_bootstrap::RuntimeBootstrapReceipt>,
    replay_started: tokio::sync::Notify,
    reply_to_replay: tokio::sync::Notify,
    file_lists: AtomicUsize,
    file_reads: AtomicUsize,
    file_changed: std::sync::atomic::AtomicBool,
    controls: controls::ControlWitness,
}

impl NativeReceiver {
    async fn start(sandbox: &mut Sandbox) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let client = Self::client(address);
        let mut home =
            crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(
                &sandbox.id,
            );
        home.request.scope = Some(
            HomeVolumeScope::from_authority(
                "native-vct-empty-v1",
                &["fixture", "fixture", "fixture"],
            )
            .unwrap(),
        );
        let mut pool = home.native_pool.take().unwrap().request.pool.spec;
        pool.cpu_millis = sandbox.profile.content.cpu_millis;
        pool.memory_mib = sandbox.profile.content.memory_mib;
        let deployment = HostedDeployment {
            image: pool.image.clone(),
            ..Default::default()
        };
        let image = &deployment.image.uri;
        let attachment = client
            .warm_pools()
            .fixture_native_home(home.request.clone(), &pool)
            .unwrap();
        let claim = attachment
            .receipt
            .native_authority
            .as_ref()
            .unwrap()
            .claim
            .clone();
        home.native_pool = Some(Box::new(SandboxNativePool {
            request: claim.request.clone(),
            claim: Some(claim),
            cleanup: None,
            cleaned: false,
        }));
        home.receipt = None;
        home.bind(attachment.receipt.clone()).unwrap();
        let binding = sandbox.runtime.as_mut().unwrap();
        binding.runtime_id = HANDLE.into();
        binding.runtime_version = image.clone();
        binding.boot_id = Some(BOOT.into());
        sandbox.lifecycle.home = Some(Box::new(home));
        let adoption = crate::sandbox::runtime_attachment::retained_runtime_request(
            sandbox,
            sandbox.runtime.as_ref().unwrap(),
            "fixture",
        )
        .unwrap();
        let request = deployment.render(&adoption.spec).unwrap();
        let (claim, sandbox, volume) = client
            .warm_pools()
            .fixture_native_runtime_objects(&attachment, &request)
            .unwrap();
        let state = Arc::new(ReceiverState {
            sandbox,
            claim,
            volume,
            pods: json!({
                "apiVersion":"v1", "kind":"PodList", "metadata":{"resourceVersion":"8"},
                "items":[{
                    "metadata":{"name":"member", "namespace":"fixture", "uid":"pod-uid",
                        "labels":{"cma/control-plane":"fixture", "agents.x-k8s.io/sandbox-name-hash":sandbox_name_hash()},
                        "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
                            "name":"member", "uid":"sandbox-uid", "controller":true}]},
                    "spec":{"containers":[{"name":"runtime","image":image}]},
                    "status":{"phase":"Running", "podIP":"192.0.2.1", "conditions":[{"type":"Ready", "status":"True"}],
                        "containerStatuses":[{"name":"runtime", "image":image, "imageID":format!("containerd://sha256:{}", "a".repeat(64)),
                            "ready":true, "restartCount":0, "containerID":"containerd://fixture",
                            "state":{"running":{"startedAt":"2026-01-01T00:00:00Z"}}}]}
                }]
            }),
            boot_id: std::sync::Mutex::new(BOOT),
            ready_probes: AtomicUsize::new(0),
            assignments: AtomicUsize::new(0),
            assigned: Default::default(),
            replay_started: Default::default(),
            reply_to_replay: Default::default(),
            file_lists: AtomicUsize::new(0),
            file_reads: AtomicUsize::new(0),
            file_changed: Default::default(),
            controls: Default::default(),
        });
        let router =
            Router::new()
                .route(
                    "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes/member",
                    get(|State(state): State<Arc<ReceiverState>>| async move {
                        Json(state.sandbox.clone())
                    }),
                )
                .route(
                    "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims/{name}",
                    get(|State(state): State<Arc<ReceiverState>>, axum::extract::Path(name): axum::extract::Path<String>| async move {
                        assert_eq!(state.claim["metadata"]["name"], name);
                        Json(state.claim.clone())
                    }),
                )
                .route(
                    "/api/v1/namespaces/fixture/persistentvolumeclaims/home-member",
                    get(|State(state): State<Arc<ReceiverState>>| async move { Json(state.volume.clone()) }),
                )
                .route(
                    "/api/v1/namespaces/fixture/pods",
                    get(|State(state): State<Arc<ReceiverState>>| async move {
                        Json(state.pods.clone())
                    }),
                )
                .route(
                    "/api/v1/namespaces/fixture/pods/member",
                    get(|State(state): State<Arc<ReceiverState>>| async move {
                        Json(state.pods["items"][0].clone())
                    }),
                )
                .route(
                    "/api/v1/namespaces/fixture/pods/member/portforward",
                    get(portforward),
                )
                .route("/api/v1/namespaces/fixture/pods/member/exec", get(files::assign))
                .with_state(state.clone());
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            address,
            deployment,
            state,
            task,
        }
    }

    fn client(address: SocketAddr) -> AgentSandboxClient {
        AgentSandboxClient::new(Self::kube(address), Self::config(), "fixture").unwrap()
    }

    fn kube(address: SocketAddr) -> kube::Client {
        kube::Client::try_from(kube::Config::new(
            format!("http://{address}").parse().unwrap(),
        ))
        .unwrap()
    }

    fn config() -> AgentSandboxConfig {
        AgentSandboxConfig {
            namespace: "fixture".into(),
            deployment: "fixture".into(),
            runtime_class: None,
            service_account: "runtime".into(),
            image_pull_secrets: vec![],
            template_network_policy: None,
            template_fs_group_change_policy: None,
            native_claim_guard_enabled: false,
            native_resume_placement_enabled: false,
            runtime_startup_breaker_enabled: false,
            control_key: "fixture".repeat(8),
        }
    }

    fn replica(&self) -> (Arc<CodexAdapter>, Arc<ProviderHostedControlTransport>) {
        let client = Self::client(self.address);
        let transport = Arc::new(
            ProviderHostedControlTransport::for_agent_sandbox_with_transport(
                client.clone(),
                NativeRuntimeTransport::KubernetesPortforward,
            )
            .unwrap(),
        );
        let backend = AgentSandboxBackend::new(client, transport.clone());
        (
            Arc::new(
                CodexAdapter::with_backend(
                    backend,
                    CodexSandboxSpec {
                        deployment: self.deployment.clone(),
                        ..Default::default()
                    },
                )
                .with_home_volumes(Arc::new(
                    layer3_adapter::agent_sandbox::NativeHomeVolumes::new(
                        Self::kube(self.address),
                        Self::config(),
                        "fixture",
                    )
                    .unwrap(),
                )),
            ),
            transport,
        )
    }
}

impl Drop for NativeReceiver {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn portforward(State(state): State<Arc<ReceiverState>>, ws: WebSocketUpgrade) -> Response {
    ws.protocols(["v5.channel.k8s.io"])
        .on_upgrade(move |socket| ready_response(socket, state))
}

async fn ready_response(mut socket: WebSocket, state: Arc<ReceiverState>) {
    for channel in [0, 1] {
        let mut frame = vec![channel];
        frame.extend(9090u16.to_le_bytes());
        socket.send(Message::Binary(frame.into())).await.unwrap();
    }
    let mut request = Vec::new();
    let (head, body) = loop {
        let Some(Ok(Message::Binary(bytes))) = socket.recv().await else {
            return;
        };
        assert_eq!(bytes[0], 0);
        request.extend_from_slice(&bytes[1..]);
        assert!(request.len() <= 8192);
        let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") else {
            continue;
        };
        let head = std::str::from_utf8(&request[..end]).unwrap();
        let length = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, value)| value.trim().parse::<usize>().unwrap());
        if request.len() == end + 4 + length {
            break (head, &request[end + 4..]);
        }
    };
    let boot_id = *state.boot_id.lock().unwrap();
    let body = if head.starts_with("GET /readyz ") {
        state.ready_probes.fetch_add(1, Ordering::SeqCst);
        json!({"status":"ready", "desktop":"ready", "boot_id":boot_id}).to_string()
    } else if let Some(response) = state.controls.ownership(head, body) {
        response.to_string()
    } else {
        assert!(head.starts_with("POST /runtime/control "));
        use layer3_adapter::wire::{RequestFrame, ResponseFrame};
        let frame = serde_json::from_slice(body).unwrap();
        let response = match frame {
            RequestFrame::Browser(request) => state.controls.browser(head, request),
            RequestFrame::ListAgentFiles(request) => {
                state.file_lists.fetch_add(1, Ordering::SeqCst);
                files::list_marker(&request)
            }
            RequestFrame::ReadAgentFile(request) => {
                state.file_reads.fetch_add(1, Ordering::SeqCst);
                assert_eq!(request.boot_id, boot_id);
                files::read_marker(&request, state.file_changed.load(Ordering::SeqCst))
            }
            RequestFrame::RuntimeStatus(status) => {
                let annotations = &state.sandbox["metadata"]["annotations"];
                assert_eq!(annotations["cma/sandbox"], status.sandbox_id);
                assert_eq!(annotations["cma/home-identity"], status.home_identity);
                assert_eq!(status.generation, 1);
                let reply = serde_json::from_value(json!({
            "sandbox_id":status.sandbox_id, "generation":status.generation, "home_identity":status.home_identity,
            "boot_id":boot_id, "agent_filesystem":true, "installation_ready":true, "credential_ready":true,
            "restore_pending":false, "agent_processes":1
        })).unwrap();
                ResponseFrame::RuntimeStatus(reply)
            }
            _ => panic!("unexpected receiver operation"),
        };
        serde_json::to_string(&response).unwrap()
    };
    let wire = format!(
        "HTTP/1.1 200 OK\r\n{}: application/json\r\n{}: {}\r\nConnection: close\r\n\r\n{body}",
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        body.len(),
    );
    let mut frame = vec![0];
    frame.extend_from_slice(wire.as_bytes());
    socket.send(Message::Binary(frame.into())).await.unwrap();
    let _ = socket.send(Message::Close(None)).await;
}

fn sandbox_name_hash() -> String {
    let hash = "member".bytes().fold(2_166_136_261u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    format!("{hash:08x}")
}
