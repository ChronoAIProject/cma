#[path = "fake_provider/responses.rs"]
mod responses;
use responses::{recovery_events, recovery_snapshot, responses};
#[path = "fake_provider/context.rs"]
mod context;
#[path = "fake_provider/routed.rs"]
mod routed;
use context::event_context;
#[path = "fake_provider/reset.rs"]
mod reset;

use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use axum::{
    body::{Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use futures_util::{stream, StreamExt};
use serde_json::{json, Value};
use tokio::{
    net::TcpListener,
    sync::{oneshot, Notify, Semaphore},
    time::sleep,
};

#[derive(Debug, Clone)]
pub struct FakeProviderConfig {
    pub reset: reset::Controls,
    pub response_refusal: Option<(u16, String)>,
    pub inspection_agent: Option<(String, String)>,
    pub response_delay: Duration,
    pub terminal_delay: Duration,
    pub terminal_gate: Option<Arc<Semaphore>>,
    pub header_delay: Duration,
    pub response_gate: Option<Arc<Semaphore>>,
    pub snapshot_gate: Option<Arc<Semaphore>>,
    /// A header delay for turns whose input carries an attachment block only,
    /// so a test can hold media turns while text turns answer at once.
    pub attachment_delay: Duration,
    /// Holds attachment response headers until the test releases one permit per turn.
    pub attachment_gate: Option<Arc<Semaphore>>,
    pub missing_turn_once: bool,
    pub busy_always: bool,
    pub frames: Option<Vec<Value>>,
    pub busy_once: bool,
    pub busy_retry_after: Option<u64>,
    pub conversation_missing_once: bool,
    /// Ordered conversation PUT refusals, before the default successful creation.
    pub conversation_statuses: Vec<(u16, String)>,
    pub conversation_delete_status: Option<(u16, String)>,
    pub malformed_frame: bool,
    pub disconnect_after: Option<usize>,
    pub recovery_status: Option<&'static str>,
    pub recovery_replay_status: Option<&'static str>,
    pub recovery_wrong_metadata: bool,
    pub reject_binding: bool,
    pub binding_pause: Option<Arc<BindingPause>>,
    /// Exact binding PUT refusals by zero-based attempt; other attempts succeed.
    pub binding_failures: std::collections::BTreeMap<usize, (u16, Value)>,
    pub text: String,
    pub unknown_event: bool,
    pub in_progress_first: bool,
    /// Statuses that binding deletions answer instead of 204, by binding ID.
    pub unbind_status: std::collections::BTreeMap<String, u16>,
    /// Model durable exact command admission rather than replaying every POST.
    pub exact_admission: bool,
    pub admission_barrier: Option<Arc<tokio::sync::Barrier>>,
    pub context_status: Option<u16>,
    pub context_override: Option<Value>,
    pub context_delay: Duration,
    pub context_steps: Vec<(Duration, Option<u16>, Option<String>)>,
}

#[derive(Debug)]
pub struct BindingPause {
    pub accepted: Notify,
    pub release: Semaphore,
}

impl Default for FakeProviderConfig {
    fn default() -> Self {
        Self {
            reset: Default::default(),
            response_refusal: None,
            inspection_agent: None,
            response_delay: Duration::ZERO,
            terminal_delay: Duration::ZERO,
            terminal_gate: None,
            header_delay: Duration::ZERO,
            response_gate: None,
            snapshot_gate: None,
            attachment_delay: Duration::ZERO,
            attachment_gate: None,
            missing_turn_once: false,
            busy_always: false,
            frames: None,
            busy_once: false,
            busy_retry_after: None,
            conversation_missing_once: false,
            conversation_statuses: Vec::new(),
            conversation_delete_status: None,
            malformed_frame: false,
            disconnect_after: None,
            recovery_status: None,
            recovery_replay_status: None,
            recovery_wrong_metadata: false,
            reject_binding: false,
            binding_pause: None,
            binding_failures: std::collections::BTreeMap::new(),
            text: "hello".into(),
            unknown_event: false,
            in_progress_first: false,
            unbind_status: std::collections::BTreeMap::new(),
            exact_admission: false,
            admission_barrier: None,
            context_status: None,
            context_override: None,
            context_delay: Duration::ZERO,
            context_steps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedRequest {
    pub received_at: Instant,
    pub method: String,
    pub path: String,
    pub authorization: Option<String>,
    pub idempotency_key: Option<String>,
    pub content_type: Option<String>,
    pub body: String,
}

struct StateData {
    config: FakeProviderConfig,
    routed: bool,
    routed_responses: Mutex<routed::Responses>,
    /// Every request in arrival order, event-context reads included.
    requests: Mutex<Vec<ReceivedRequest>>,
    admitted: Mutex<Vec<ReceivedRequest>>,
    busy_once: AtomicBool,
    conversation_missing_once: AtomicBool,
    missing_turn_once: AtomicBool,
    conversation_attempt: AtomicUsize,
    binding_attempt: AtomicUsize,
    context_attempt: AtomicUsize,
    resets: Mutex<reset::Ledger>,
}

impl StateData {
    fn new(config: FakeProviderConfig, routed: bool) -> Self {
        let busy_once = config.busy_once;
        let missing_once = config.conversation_missing_once;
        let missing_turn_once = config.missing_turn_once;
        Self {
            config,
            routed,
            routed_responses: Mutex::default(),
            requests: Mutex::new(Vec::new()),
            admitted: Mutex::new(Vec::new()),
            busy_once: AtomicBool::new(busy_once),
            conversation_missing_once: AtomicBool::new(missing_once),
            missing_turn_once: AtomicBool::new(missing_turn_once),
            conversation_attempt: AtomicUsize::new(0),
            binding_attempt: AtomicUsize::new(0),
            context_attempt: AtomicUsize::new(0),
            resets: Mutex::new(Default::default()),
        }
    }
}

pub struct FakeProvider {
    base_url: String,
    state: Arc<StateData>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl FakeProvider {
    #[allow(dead_code)]
    pub async fn start(config: FakeProviderConfig) -> Self {
        Self::build(config, false).await
    }

    #[allow(dead_code)]
    pub async fn start_routed(config: FakeProviderConfig) -> Self {
        Self::build(config, true).await
    }

    async fn build(config: FakeProviderConfig, routed: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(StateData::new(config, routed));
        let router = Router::new()
            .route("/.well-known/agent-card.json", get(agent_card))
            .route(
                "/api/v1/cmaeg/bindings/{binding_id}",
                put(bind).delete(unbind),
            )
            .route(
                "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}",
                put(ensure_conversation).delete(delete_conversation).get(inspect_conversation),
            )
            .route("/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/events/{event_id}", get(event_context))
            .route("/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/resets", post(reset::reset))
            .route("/api/v2/responses", post(responses))
            .route("/api/v2/responses/{response_id}", get(recovery_snapshot))
            .route("/api/v2/responses/{response_id}/events", get(recovery_events))
            .with_state(state.clone());
        let (shutdown, signal) = oneshot::channel();
        tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = signal.await;
                })
                .await
                .unwrap();
        });
        Self {
            base_url: format!("http://{address}"),
            state,
            shutdown: Some(shutdown),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The requests that change provider state, in arrival order. Event-context
    /// reads are left out, so the call counts tests assert stay independent
    /// of the agent's own context lookups.
    pub fn requests(&self) -> Vec<ReceivedRequest> {
        self.log()
            .into_iter()
            .filter(|request| request.method != "GET")
            .collect()
    }

    /// Every request in arrival order, including event-context reads.
    pub fn log(&self) -> Vec<ReceivedRequest> {
        self.state.requests.lock().unwrap().clone()
    }

    // This fixture is compiled independently by many integration test crates;
    // only admission/replay tests inspect its accepted-command ledger.
    #[allow(dead_code)]
    pub fn admitted(&self) -> Vec<ReceivedRequest> {
        self.state.admitted.lock().unwrap().clone()
    }

    #[allow(dead_code)]
    pub async fn wait_for_posts(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self
                .requests()
                .iter()
                .filter(|r| r.method == "POST")
                .count()
                < count
            {
                sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("provider received expected Responses POSTs");
    }

    #[allow(dead_code)]
    pub async fn wait_for_reads(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self.log().iter().filter(|r| r.method == "GET").count() < count {
                sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("provider received expected recovery GETs");
    }

    pub async fn close(mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

async fn agent_card() -> Json<Value> {
    Json(
        json!({"name":"fake","capabilities":{"streaming":true,"activity_items":true,"client_tools":true,"cancel":true,"rich_input":true}}),
    )
}

async fn bind(
    State(state): State<Arc<StateData>>,
    Path(binding_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    record(
        &state,
        "PUT",
        format!("/api/v1/cmaeg/bindings/{binding_id}"),
        headers,
        body,
    );
    let attempt = state.binding_attempt.fetch_add(1, Ordering::SeqCst);
    if let Some((status, response)) = state.config.binding_failures.get(&attempt) {
        return (
            StatusCode::from_u16(*status).unwrap(),
            Json(response.clone()),
        )
            .into_response();
    }
    if state.config.reject_binding {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"code":"profile_refused"})),
        )
            .into_response();
    }
    if let Some(pause) = &state.config.binding_pause {
        pause.accepted.notify_one();
        pause.release.acquire().await.unwrap().forget();
    }
    Json(json!({"binding_id":binding_id,"level":"l3","honoured":["profile"],"refused":[{"field":"context.mcp_servers","reason":"not supported"}]}))
        .into_response()
}

async fn unbind(
    State(state): State<Arc<StateData>>,
    Path(binding_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    record(
        &state,
        "DELETE",
        format!("/api/v1/cmaeg/bindings/{binding_id}"),
        headers,
        body,
    );
    match state.config.unbind_status.get(&binding_id) {
        Some(status) => StatusCode::from_u16(*status).unwrap().into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

async fn ensure_conversation(
    State(state): State<Arc<StateData>>,
    Path((binding_id, conversation_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    record(
        &state,
        "PUT",
        format!("/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}"),
        headers,
        body,
    );
    let attempt = state.conversation_attempt.fetch_add(1, Ordering::SeqCst);
    if let Some((status, code)) = state.config.conversation_statuses.get(attempt) {
        return (
            StatusCode::from_u16(*status).unwrap(),
            Json(json!({"code":code})),
        )
            .into_response();
    }
    if state
        .conversation_missing_once
        .swap(false, Ordering::SeqCst)
    {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"code":"conversation_missing"})),
        )
            .into_response();
    }
    if state.routed {
        state.missing_turn_once.store(false, Ordering::SeqCst);
    }
    StatusCode::CREATED.into_response()
}

async fn delete_conversation(
    State(state): State<Arc<StateData>>,
    Path((binding_id, conversation_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    record(
        &state,
        "DELETE",
        format!("/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}"),
        headers,
        body,
    );
    if let Some((status, code)) = &state.config.conversation_delete_status {
        return (
            StatusCode::from_u16(*status).unwrap(),
            Json(json!({"code":code})),
        )
            .into_response();
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn inspect_conversation(
    State(state): State<Arc<StateData>>,
    Path((binding, conversation)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    record(
        &state,
        "GET",
        format!("/api/v1/cmaeg/bindings/{binding}/conversations/{conversation}"),
        headers,
        Bytes::new(),
    );
    if let Some(view) = reset::inspection(&state, &binding, &conversation) {
        return Json(view).into_response();
    }
    match &state.config.inspection_agent {
        Some((agent_id, status)) => Json(json!({"binding_id":binding, "generation":1,
            "conversation_id":conversation,"agent_id":agent_id,"state":"ready","agent_status":status})).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"code":"binding_not_found"}))).into_response(),
    }
}

fn record(state: &StateData, method: &str, path: String, headers: HeaderMap, body: Bytes) {
    let request = received(method, path, &headers, &body);
    state.requests.lock().unwrap().push(request);
}

fn received(method: &str, path: String, headers: &HeaderMap, body: &[u8]) -> ReceivedRequest {
    ReceivedRequest {
        received_at: Instant::now(),
        method: method.into(),
        path,
        authorization: headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned),
        idempotency_key: headers
            .get("idempotency-key")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned),
        content_type: headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned),
        body: String::from_utf8_lossy(body).into_owned(),
    }
}
