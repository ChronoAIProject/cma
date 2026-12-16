//! Loopback HTTP proxy over Kubernetes port forwarding and adapter observer for Prepared Ready tests.
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::{to_bytes, Body};
use axum::extract::State;
use axum::http::{header, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use layer3_adapter::agent_sandbox::{NativePoolBinding, NativePoolControl};
use layer3_adapter::codex::CodexAdapter;
use layer3_adapter::owner_protocol::{OWNER_HEADER, SANDBOX_OWNER_HEADER};
use layer3_adapter::wire::v4::{
    BootstrapPreparedRuntimeRequest, BootstrapPreparedRuntimeResponse, BootstrapRuntimeRequest,
    BootstrapRuntimeResponse, InitializeWorkspaceRequest, InitializeWorkspaceResponse,
    OpenAgentCompleteReceipt, OpenAgentCompleteRequest, OpenAgentCompleteResponse,
    BOOTSTRAP_RUNTIME_PATH, INITIALIZE_WORKSPACE_PATH, OPEN_AGENT_COMPLETE_PATH,
};
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    HomeVolumeRequest, HomeVolumeStore, PreparedAgentStatus, PreparedAgentStatusRequest,
    ResourceReading, RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection, RuntimeObservation,
    RuntimeProvisionRequest, RuntimeStatus, SandboxAdapter, SandboxSpec,
};
use tokio::sync::{mpsc, oneshot};

use super::k8s_api::ApiState;
use super::runtime_process::RealRuntimeProcess;

pub(super) struct Barrier {
    reached: Mutex<Option<oneshot::Sender<()>>>,
    release: tokio::sync::Mutex<Option<oneshot::Receiver<()>>>,
}

impl Barrier {
    pub(super) fn pair() -> (Arc<Self>, oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (reached_tx, reached_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        let barrier = Arc::new(Self {
            reached: Mutex::new(Some(reached_tx)),
            release: tokio::sync::Mutex::new(Some(release_rx)),
        });
        (barrier, reached_rx, release_tx)
    }

    pub(super) async fn pause(&self) {
        if let Some(tx) = self.reached.lock().unwrap().take() {
            let _ = tx.send(());
        }
        let rx = self.release.lock().await.take();
        if let Some(rx) = rx {
            let _ = rx.await;
        }
    }
}

#[derive(Default)]
pub(super) struct TransportTelemetry {
    pub status_requests: Mutex<Vec<PreparedAgentStatusRequest>>,
    pub status_responses: Mutex<Vec<ResponseFrame>>,
    pub open_requests: Mutex<Vec<OpenAgentCompleteRequest>>,
    pub open_receipts: Mutex<Vec<OpenAgentCompleteReceipt>>,
    pub status_response_k8s_cursors: Mutex<Vec<usize>>,
    pub runtime_status_calls: AtomicUsize,
    pub status_calls: AtomicUsize,
    pub open_mutations: AtomicUsize,
    pub owner_headers: AtomicUsize,
    pub owner_claims: AtomicUsize,
    pub ws_upgrades: AtomicUsize,
    pub output_ack_or_drain_calls: AtomicUsize,
    pub retire_calls: AtomicUsize,
}

struct ProxyInner {
    runtime: Arc<Mutex<Option<Arc<RealRuntimeProcess>>>>,
    k8s_state: Arc<Mutex<ApiState>>,
    http: reqwest::Client,
    telemetry: Arc<TransportTelemetry>,
    before_status: Mutex<Option<Arc<Barrier>>>,
    after_status: Mutex<Option<Arc<Barrier>>>,
}

pub(super) struct SupervisorProxy {
    pub address: SocketAddr,
    pub telemetry: Arc<TransportTelemetry>,
    inner: Arc<ProxyInner>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for SupervisorProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl SupervisorProxy {
    pub(super) async fn start(
        runtime: Arc<Mutex<Option<Arc<RealRuntimeProcess>>>>,
        k8s_state: Arc<Mutex<ApiState>>,
    ) -> Self {
        let telemetry = Arc::new(TransportTelemetry::default());
        let inner = Arc::new(ProxyInner {
            runtime,
            k8s_state,
            http: reqwest::Client::new(),
            telemetry: Arc::clone(&telemetry),
            before_status: Mutex::new(None),
            after_status: Mutex::new(None),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new()
            .fallback(forward_http)
            .with_state(Arc::clone(&inner));
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            address,
            telemetry,
            inner,
            task,
        }
    }

    pub(super) fn arm_before_status(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (barrier, reached, release) = Barrier::pair();
        *self.inner.before_status.lock().unwrap() = Some(barrier);
        (reached, release)
    }

    pub(super) fn arm_after_status(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (barrier, reached, release) = Barrier::pair();
        *self.inner.after_status.lock().unwrap() = Some(barrier);
        (reached, release)
    }
}

async fn forward_http(State(inner): State<Arc<ProxyInner>>, req: Request<Body>) -> Response {
    let (parts, body) = req.into_parts();
    let path = parts.uri.path().to_owned();
    let path_and_query = parts
        .uri
        .path_and_query()
        .map(|pq| pq.as_str().to_owned())
        .unwrap_or_else(|| path.clone());
    let raw_body = to_bytes(body, 8 * 1024 * 1024).await.unwrap().to_vec();

    if parts.headers.contains_key(OWNER_HEADER) || parts.headers.contains_key(SANDBOX_OWNER_HEADER)
    {
        inner.telemetry.owner_headers.fetch_add(1, Ordering::SeqCst);
    }
    if parts
        .headers
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
        || path.contains("/conversation")
    {
        inner.telemetry.ws_upgrades.fetch_add(1, Ordering::SeqCst);
    }
    if path.contains("ownership") {
        inner.telemetry.owner_claims.fetch_add(1, Ordering::SeqCst);
    }
    if path.contains("/ack") || path.contains("/drain") || path.contains("/output") {
        inner
            .telemetry
            .output_ack_or_drain_calls
            .fetch_add(1, Ordering::SeqCst);
    }
    if path.contains("/retire") || path.contains("/purge") || path.contains("/stop") {
        inner.telemetry.retire_calls.fetch_add(1, Ordering::SeqCst);
    }

    let Some(proc) = inner.runtime.lock().unwrap().clone() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "runtime not assigned").into_response();
    };

    let mut is_prepared_status = false;
    let mut outbound_body = raw_body.clone();
    if path == "/runtime/control" {
        if let Ok(frame) = serde_json::from_slice::<RequestFrame>(&raw_body) {
            match frame {
                RequestFrame::RuntimeStatus(_) => {
                    inner
                        .telemetry
                        .runtime_status_calls
                        .fetch_add(1, Ordering::SeqCst);
                }
                RequestFrame::PreparedAgentStatus(status_req) => {
                    is_prepared_status = true;
                    inner.telemetry.status_calls.fetch_add(1, Ordering::SeqCst);
                    inner
                        .telemetry
                        .status_requests
                        .lock()
                        .unwrap()
                        .push(status_req);
                    let before = inner.before_status.lock().unwrap().take();
                    if let Some(barrier) = before {
                        barrier.pause().await;
                    }
                }
                _ => {}
            }
        }
    } else if path == OPEN_AGENT_COMPLETE_PATH {
        inner
            .telemetry
            .open_mutations
            .fetch_add(1, Ordering::SeqCst);
        let mut parsed: OpenAgentCompleteRequest = serde_json::from_slice(&raw_body).unwrap();
        translate_open_request_home(&mut parsed, &proc.home_path);
        inner
            .telemetry
            .open_requests
            .lock()
            .unwrap()
            .push(parsed.clone());
        outbound_body = serde_json::to_vec(&parsed).unwrap();
    }

    let mut builder = inner
        .http
        .request(parts.method, format!("{}{path_and_query}", proc.base_url()))
        .body(outbound_body);
    for (name, value) in &parts.headers {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "content-type" || lower.starts_with("x-cma-") {
            builder = builder.header(name, value);
        }
    }
    let upstream = match builder.send().await {
        Ok(res) => res,
        Err(err) => {
            return (StatusCode::BAD_GATEWAY, format!("upstream error: {err}")).into_response();
        }
    };
    let status = upstream.status();
    let content_type = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or_else(|| header::HeaderValue::from_static("application/json"));
    let mut reply_bytes = upstream.bytes().await.unwrap().to_vec();

    if is_prepared_status {
        let k8s_cursor = inner.k8s_state.lock().unwrap().calls.len();
        inner
            .telemetry
            .status_response_k8s_cursors
            .lock()
            .unwrap()
            .push(k8s_cursor);
        if let Ok(frame) = serde_json::from_slice::<ResponseFrame>(&reply_bytes) {
            inner.telemetry.status_responses.lock().unwrap().push(frame);
        }
        let after = inner.after_status.lock().unwrap().take();
        if let Some(barrier) = after {
            barrier.pause().await;
        }
    } else if status.is_success() && path == BOOTSTRAP_RUNTIME_PATH {
        let mut parsed: BootstrapRuntimeResponse = serde_json::from_slice(&reply_bytes).unwrap();
        let workspace = &mut parsed.receipt.default_workspace;
        workspace.path = normalize_home(&workspace.path, &proc.home_path);
        reply_bytes = serde_json::to_vec(&parsed).unwrap();
    } else if status.is_success() && path == INITIALIZE_WORKSPACE_PATH {
        let mut parsed: InitializeWorkspaceResponse = serde_json::from_slice(&reply_bytes).unwrap();
        parsed.receipt.workspace.path =
            normalize_home(&parsed.receipt.workspace.path, &proc.home_path);
        reply_bytes = serde_json::to_vec(&parsed).unwrap();
    } else if status.is_success() && path == OPEN_AGENT_COMPLETE_PATH {
        let mut parsed: OpenAgentCompleteResponse = serde_json::from_slice(&reply_bytes).unwrap();
        parsed.receipt.resources.worktree_path =
            normalize_home(&parsed.receipt.resources.worktree_path, &proc.home_path);
        parsed.receipt.resources.home =
            normalize_home(&parsed.receipt.resources.home, &proc.home_path);
        inner
            .telemetry
            .open_receipts
            .lock()
            .unwrap()
            .push(parsed.receipt.clone());
        reply_bytes = serde_json::to_vec(&parsed).unwrap();
    }

    (status, [(header::CONTENT_TYPE, content_type)], reply_bytes).into_response()
}

fn translate_open_request_home(req: &mut OpenAgentCompleteRequest, runtime_home: &str) {
    for link in &mut req.request.resources.symlinks {
        if let Some(rest) = link.target.strip_prefix("/home/cma") {
            link.target = format!("{runtime_home}{rest}");
        }
    }
    for value in req.request.launch.env.values_mut() {
        if let Some(rest) = value.strip_prefix("/home/cma") {
            *value = format!("{runtime_home}{rest}");
        }
    }
}

fn normalize_home(path: &str, runtime_home: &str) -> String {
    match path.strip_prefix(runtime_home) {
        Some(rest) => format!("/home/cma{rest}"),
        None => path.to_owned(),
    }
}

pub(super) struct ObservingAdapter {
    inner: Arc<CodexAdapter>,
    pub status_results: Mutex<Vec<layer3_adapter::Result<PreparedAgentStatus>>>,
    pub reconnect_calls: AtomicUsize,
    before_return_ok: Mutex<Option<Arc<Barrier>>>,
    status_refusal: std::sync::atomic::AtomicBool,
}

impl ObservingAdapter {
    pub(super) fn new(inner: Arc<CodexAdapter>) -> Self {
        Self {
            inner,
            status_results: Mutex::new(Vec::new()),
            reconnect_calls: AtomicUsize::new(0),
            before_return_ok: Mutex::new(None),
            status_refusal: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub(super) fn refuse_next_prepared_health(&self) {
        self.status_refusal.store(true, Ordering::SeqCst);
    }

    pub(super) fn arm_hold_before_commit(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (barrier, reached, release) = Barrier::pair();
        *self.before_return_ok.lock().unwrap() = Some(barrier);
        (reached, release)
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for ObservingAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        self.inner.capabilities()
    }
    fn home_volumes(&self) -> Option<&dyn HomeVolumeStore> {
        self.inner.home_volumes()
    }
    async fn reserve_home_request(
        &self,
        req: &RuntimeProvisionRequest,
        home: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeRequest> {
        let mut reserved = self.inner.reserve_home_request(req, home).await?;
        if reserved.scope.is_none() {
            reserved.scope = self.inner.home_volumes().and_then(|s| s.allocation_scope());
        }
        Ok(reserved)
    }
    fn native_pools(&self) -> Option<&dyn NativePoolControl> {
        self.inner.native_pools()
    }
    fn native_pools_for_home(
        &self,
        home: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<Option<&dyn NativePoolControl>> {
        self.inner.native_pools_for_home(home)
    }
    async fn select_native_pool(
        &self,
        req: &RuntimeProvisionRequest,
        home: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<Option<NativePoolBinding>> {
        self.inner.select_native_pool(req, home).await
    }
    async fn provision(&self, spec: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(spec).await
    }
    async fn provision_runtime(
        &self,
        req: &RuntimeProvisionRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision_runtime(req).await
    }
    async fn adopt_runtime(
        &self,
        req: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.inner.adopt_runtime(req).await
    }
    async fn inspect_runtime(
        &self,
        req: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
        self.inner.inspect_runtime(req).await
    }
    async fn runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<RuntimeStatus> {
        self.inner.runtime_status(handle).await
    }
    async fn prepared_agent_status(
        &self,
        handle: &RuntimeHandle,
        req: &PreparedAgentStatusRequest,
    ) -> layer3_adapter::Result<PreparedAgentStatus> {
        let outcome = if self.status_refusal.swap(false, Ordering::SeqCst) {
            Err(layer3_adapter::AdapterError::Rejected(
                "fixture health refusal".into(),
            ))
        } else {
            self.inner.prepared_agent_status(handle, req).await
        };
        self.status_results.lock().unwrap().push(outcome.clone());
        if outcome.is_ok() {
            let hold = self.before_return_ok.lock().unwrap().take();
            if let Some(barrier) = hold {
                barrier.pause().await;
            }
        }
        outcome
    }
    async fn bootstrap_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &BootstrapRuntimeRequest,
    ) -> layer3_adapter::Result<BootstrapRuntimeResponse> {
        self.inner.bootstrap_runtime(handle, request).await
    }
    async fn bootstrap_prepared_runtime(
        &self,
        handle: &RuntimeHandle,
        req: &BootstrapPreparedRuntimeRequest,
    ) -> layer3_adapter::Result<BootstrapPreparedRuntimeResponse> {
        self.inner.bootstrap_prepared_runtime(handle, req).await
    }
    async fn initialize_workspace(
        &self,
        handle: &RuntimeHandle,
        req: &InitializeWorkspaceRequest,
    ) -> layer3_adapter::Result<InitializeWorkspaceResponse> {
        self.inner.initialize_workspace(handle, req).await
    }
    async fn open_agent_complete(
        &self,
        handle: &RuntimeHandle,
        req: &OpenAgentCompleteRequest,
    ) -> layer3_adapter::Result<OpenAgentCompleteResponse> {
        self.inner.open_agent_complete(handle, req).await
    }
    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: &str,
        _: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.reconnect_calls.fetch_add(1, Ordering::SeqCst);
        Err(AdapterError::Rejected("forbidden reconnect_agent".into()))
    }
    async fn resources(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        self.inner.resources(handle).await
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}
