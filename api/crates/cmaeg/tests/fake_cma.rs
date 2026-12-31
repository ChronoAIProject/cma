use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, put},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::json;
use tokio::{sync::oneshot, task::JoinHandle};

#[path = "support/refusing_port.rs"]
mod refusing_port;
use refusing_port::RefusingPort;

#[derive(Clone)]
struct Stored {
    owner: String,
    blob: Vec<u8>,
    version: u64,
    expires_at: Option<i64>,
}

#[derive(Clone)]
struct StateData {
    records: Arc<Mutex<BTreeMap<String, Arc<Stored>>>>,
    pub fail_put: Arc<AtomicBool>,
    put_failures: Arc<AtomicU64>,
    pub get_delay_ms: Arc<AtomicU64>,
    pub get_delay_limit: Arc<AtomicU64>,
    pub delayed_gets: Arc<AtomicU64>,
    pub gets: Arc<AtomicU64>,
    /// Attempts to mutate a retained record, including refused writes.
    pub writes: Arc<AtomicU64>,
    get_failure_at: Arc<Mutex<Option<u64>>>,
    get_gate: Arc<Mutex<Option<Arc<tokio::sync::Semaphore>>>>,
    put_conflicts: Arc<AtomicU64>,
    lists: Arc<AtomicU64>,
}

impl StateData {
    fn new(fail_put: bool) -> Self {
        Self {
            records: Arc::new(Mutex::new(BTreeMap::new())),
            fail_put: Arc::new(AtomicBool::new(fail_put)),
            put_failures: Arc::default(),
            get_delay_ms: Arc::default(),
            get_delay_limit: Arc::new(AtomicU64::new(u64::MAX)),
            delayed_gets: Arc::default(),
            gets: Arc::default(),
            writes: Arc::default(),
            get_failure_at: Arc::default(),
            get_gate: Arc::default(),
            put_conflicts: Arc::default(),
            lists: Arc::default(),
        }
    }
}

pub struct FakeCma {
    pub base_url: String,
    pub fail_put: Arc<AtomicBool>,
    /// Fail only the next N writes, allowing terminal receipt persistence to recover.
    pub put_failures: Arc<AtomicU64>,
    pub get_delay_ms: Arc<AtomicU64>,
    pub get_delay_limit: Arc<AtomicU64>,
    pub delayed_gets: Arc<AtomicU64>,
    pub gets: Arc<AtomicU64>,
    /// Attempts to mutate a retained record, including refused writes.
    pub writes: Arc<AtomicU64>,
    /// Fail one zero-based record read, independently of provider availability.
    pub get_failure_at: Arc<Mutex<Option<u64>>>,
    /// Optional fixture coordination before the configured read delay starts.
    pub get_gate: Arc<Mutex<Option<Arc<tokio::sync::Semaphore>>>>,
    /// Upcoming writes to an existing record that lose a race: each first
    /// simulates a concurrent writer by bumping the version, then answers 409.
    pub put_conflicts: Arc<AtomicU64>,
    /// Record listing requests served.
    pub lists: Arc<AtomicU64>,
    state: StateData,
    port: RefusingPort,
    shutdown: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl FakeCma {
    pub async fn start(fail_put: bool) -> Self {
        let port = RefusingPort::new().await;
        let address = port.address();
        let listener = port.listen();
        let state = StateData::new(fail_put);
        let router = Router::new()
            .route("/api/v1/gateway/channel-records", get(list_records))
            .route("/api/v1/gateway/interaction-records", get(list_records))
            .route(
                "/api/v1/gateway/channel-records/{record_id}",
                put(put_record).get(get_record).delete(delete_record),
            )
            .route(
                "/api/v1/gateway/interaction-records/{record_id}",
                put(put_record).get(get_record).delete(delete_record),
            )
            // Explicit test adapter for the local Mongo WhatsApp retention class.
            // It shares the Interaction rows, but never changes the legacy route.
            .route(
                "/test/whatsapp-reaction-records/{record_id}",
                put(put_record),
            )
            // Test-only transport for the dedicated Mongo-backed persistent domain.
            .route(
                "/api/v1/gateway/thread-fence-records/{record_id}",
                put(put_record).get(get_record),
            )
            .with_state(state.clone())
            .layer(axum::middleware::from_fn(
                |request: axum::extract::Request, next: axum::middleware::Next| async move {
                    if request
                        .headers()
                        .get("authorization")
                        .is_none_or(|value| value != "Bearer cma-service")
                    {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    next.run(request).await
                },
            ));
        let (shutdown, signal) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = signal.await;
                })
                .await
                .unwrap();
        });
        Self {
            base_url: format!("http://{address}"),
            fail_put: state.fail_put.clone(),
            put_failures: state.put_failures.clone(),
            get_delay_ms: state.get_delay_ms.clone(),
            get_delay_limit: state.get_delay_limit.clone(),
            delayed_gets: state.delayed_gets.clone(),
            gets: state.gets.clone(),
            writes: state.writes.clone(),
            get_failure_at: state.get_failure_at.clone(),
            get_gate: state.get_gate.clone(),
            put_conflicts: state.put_conflicts.clone(),
            lists: state.lists.clone(),
            state,
            port,
            shutdown: Some(shutdown),
            task: Some(task),
        }
    }

    /// Store a record directly at version 1, as an earlier writer left it.
    pub fn seed(&self, record_id: &str, owner: &str, blob: Vec<u8>) {
        self.state.records.lock().unwrap().insert(
            record_id.to_owned(),
            Arc::new(Stored {
                owner: owner.to_owned(),
                blob,
                version: 1,
                expires_at: None,
            }),
        );
    }

    /// Model store TTL removal without advancing the application's wall clock.
    #[allow(dead_code)]
    pub fn expire_at(&self, now: i64) {
        self.state
            .records
            .lock()
            .unwrap()
            .retain(|_, row| row.expires_at.is_none_or(|expiry| expiry > now));
    }

    pub fn records(&self) -> BTreeMap<String, StoredView> {
        self.state
            .records
            .lock()
            .unwrap()
            .iter()
            .map(|(id, record)| {
                (
                    id.clone(),
                    StoredView {
                        owner: record.owner.clone(),
                        blob: record.blob.clone(),
                        version: record.version,
                    },
                )
            })
            .collect()
    }

    #[allow(dead_code)]
    pub fn routed_values(&self, keys: &cmaeg_core::seal::MasterKeyRing) -> Vec<serde_json::Value> {
        self.records()
            .into_iter()
            .filter_map(|(id, row)| {
                let opened = cmaeg_core::seal::open_interaction(keys, &id, &row.blob).ok()?;
                serde_json::from_slice(&opened.payload).ok()
            })
            .collect()
    }

    #[allow(dead_code)]
    pub async fn routed_phase(
        &self,
        keys: &cmaeg_core::seal::MasterKeyRing,
        phase: &str,
    ) -> serde_json::Value {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Some(state) = self.routed_values(keys).into_iter().find(|value| {
                    value["kind"] == "ordinary_route_execution_v1"
                        && value["phase"]["state"] == phase
                }) {
                    return state;
                }
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("execution did not reach {phase}"))
    }

    /// Wait on sealed execution records, including work not yet picked up by a worker.
    #[allow(dead_code)]
    pub async fn routed_settled(
        &self,
        keys: &cmaeg_core::seal::MasterKeyRing,
    ) -> Vec<serde_json::Value> {
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let values: Vec<serde_json::Value> = self
                    .records()
                    .into_iter()
                    .filter_map(|(id, row)| {
                        let opened =
                            cmaeg_core::seal::open_interaction(keys, &id, &row.blob).ok()?;
                        serde_json::from_slice(&opened.payload).ok()
                    })
                    .collect();
                let roots = values
                    .iter()
                    .filter(|value| value["kind"] == "ordinary_route_manifest_v1")
                    .count();
                let states: Vec<serde_json::Value> = values
                    .iter()
                    .filter(|value| value["kind"] == "ordinary_route_execution_v1")
                    .cloned()
                    .collect();
                if states.len() == roots
                    && states.iter().all(|state| {
                        matches!(
                            state["phase"]["state"].as_str(),
                            Some("completed" | "refused")
                        )
                    })
                {
                    return states;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("all durable routed executions settle")
    }

    #[allow(dead_code)]
    pub async fn stop_and_refuse(&mut self) {
        self.request_stop();
        if let Some(task) = self.task.take() {
            task.await.unwrap();
        }
        self.port.assert_refused().await;
    }

    pub async fn close(mut self) {
        self.request_stop();
    }

    fn request_stop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

#[derive(Clone)]
pub struct StoredView {
    pub owner: String,
    pub blob: Vec<u8>,
    pub version: u64,
}

#[derive(Debug, Deserialize)]
struct PutRequest {
    owner: String,
    blob: String,
    expected_version: Option<u64>,
    expires_at: Option<i64>,
}

#[path = "fake_cma/response.rs"]
mod response;

async fn put_record(
    State(state): State<StateData>,
    Path(record_id): Path<String>,
    uri: axum::http::Uri,
    body: Result<Json<PutRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    state.writes.fetch_add(1, Ordering::SeqCst);
    if state.fail_put.load(Ordering::SeqCst)
        || state
            .put_failures
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok()
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let Json(body) = body.unwrap();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let interaction = uri.path().contains("/interaction-records/");
    let whatsapp_reaction = uri.path().starts_with("/test/whatsapp-reaction-records/");
    if if interaction || whatsapp_reaction {
        body.expires_at.is_none_or(|expiry| {
            expiry <= now
                || expiry
                    > now
                        + if whatsapp_reaction {
                            30 * 86400
                        } else {
                            7 * 86400
                        }
        })
    } else {
        body.expires_at.is_some()
    } {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let blob = STANDARD.decode(body.blob).unwrap();
    let mut records = state.records.lock().unwrap();
    let Some(existing) = records.get_mut(&record_id) else {
        if body.expected_version.is_some() {
            return (StatusCode::CONFLICT, Json(json!({"actual":0}))).into_response();
        }
        records.insert(
            record_id.clone(),
            Arc::new(Stored {
                owner: body.owner.clone(),
                blob,
                version: 1,
                expires_at: body.expires_at,
            }),
        );
        return Json(json!({"record_id":record_id,"version":1,"updated_at":"now"})).into_response();
    };
    let existing = Arc::make_mut(existing);
    if state
        .put_conflicts
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
            left.checked_sub(1)
        })
        .is_ok()
    {
        existing.version += 1;
        return (
            StatusCode::CONFLICT,
            Json(json!({"actual":existing.version})),
        )
            .into_response();
    }
    if body.expected_version != Some(existing.version) {
        return (
            StatusCode::CONFLICT,
            Json(json!({"actual":existing.version})),
        )
            .into_response();
    }
    existing.owner = body.owner;
    existing.blob = blob;
    existing.expires_at = body.expires_at;
    existing.version += 1;
    Json(json!({"record_id":record_id,"version":existing.version,"updated_at":"now"}))
        .into_response()
}

async fn get_record(State(state): State<StateData>, Path(record_id): Path<String>) -> Response {
    let attempt = state.gets.fetch_add(1, Ordering::SeqCst);
    if state
        .get_failure_at
        .lock()
        .unwrap()
        .take_if(|at| *at == attempt)
        .is_some()
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let delay = state.get_delay_ms.load(Ordering::SeqCst);
    let delayed = delay > 0
        && (state.get_delay_limit.load(Ordering::SeqCst) == u64::MAX
            || state
                .get_delay_limit
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok());
    if delayed {
        state.delayed_gets.fetch_add(1, Ordering::SeqCst);
    }
    let gate = state.get_gate.lock().unwrap().clone();
    if let Some(gate) = gate {
        if let Ok(permit) = gate.acquire().await {
            permit.forget();
        }
    }
    if delayed {
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
    }
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let record = state
        .records
        .lock()
        .unwrap()
        .get(&record_id)
        .filter(|record| record.expires_at.is_none_or(|expiry| expiry > now))
        .cloned();
    let Some(record) = record else {
        return StatusCode::NOT_FOUND.into_response();
    };
    response::record(&record_id, &record.owner, &record.blob, record.version)
}

async fn delete_record(
    State(state): State<StateData>,
    Path(record_id): Path<String>,
    query: axum::extract::Query<BTreeMap<String, u64>>,
) -> Response {
    state.writes.fetch_add(1, Ordering::SeqCst);
    let expected = query.0.get("expected_version").copied().unwrap_or_default();
    let mut records = state.records.lock().unwrap();
    let Some(record) = records.get(&record_id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if record.version != expected {
        return (StatusCode::CONFLICT, Json(json!({"actual":record.version}))).into_response();
    }
    records.remove(&record_id);
    StatusCode::NO_CONTENT.into_response()
}

async fn list_records(
    State(state): State<StateData>,
    uri: axum::http::Uri,
    query: axum::extract::Query<BTreeMap<String, String>>,
) -> Response {
    state.lists.fetch_add(1, Ordering::SeqCst);
    let records = state.records.lock().unwrap();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let interactions = uri.path().ends_with("/interaction-records");
    let limit = query
        .get("limit")
        .and_then(|value| value.parse().ok())
        .unwrap_or(100);
    let items: Vec<_> = records.iter().filter(|(id, record)| {
        record.expires_at.is_some() == interactions
            && record.expires_at.is_none_or(|expiry| expiry > now)
            && query.get("owner").is_none_or(|owner| owner == &record.owner)
            && query.get("after").is_none_or(|after| *id > after)
    }).take(limit)
        .map(|(id, record)| json!({"record_id": id, "owner": record.owner, "version": record.version})).collect();
    let next_after = (items.len() == limit)
        .then(|| items.last())
        .flatten()
        .map(|item| &item["record_id"]);
    Json(json!({"items": items, "next_after": next_after})).into_response()
}
