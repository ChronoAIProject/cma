use super::{types::RETENTION_SECONDS, PlanStore};
use crate::ingress::routing_plan::fixture;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicI64, AtomicUsize, Ordering},
        Mutex,
    },
};

#[derive(Clone)]
pub struct Row {
    pub owner: String,
    pub blob: Vec<u8>,
    pub expiry: i64,
    pub version: u64,
}
pub struct Fault {
    pub id: String,
    pub store: bool,
    pub lose_read: bool,
    pub skip: usize,
}
pub struct Memory {
    pub rows: Mutex<BTreeMap<String, Row>>,
    pub channels: Mutex<BTreeMap<String, Row>>,
    pub flows: Mutex<BTreeMap<String, Row>>,
    pub fault: Mutex<Option<Fault>>,
    pub clock: Arc<AtomicI64>,
    realtime: bool,
    pub unavailable_reads: AtomicUsize,
    pub unavailable_read_id: Mutex<Option<String>>,
    pub hidden_reads: Mutex<Option<(String, usize)>>,
    pub interaction_reads: Mutex<BTreeMap<String, usize>>,
    pub flow_reads: Mutex<BTreeMap<String, usize>>,
    pub writes: AtomicUsize,
    pub delay_ms: AtomicUsize,
    pub after_write: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    write_barrier: Mutex<Option<(Arc<tokio::sync::Barrier>, usize)>>,
}
impl Memory {
    fn now(&self) -> i64 {
        if self.realtime {
            time::OffsetDateTime::now_utc().unix_timestamp()
        } else {
            self.clock.load(Ordering::SeqCst)
        }
    }
}
pub struct Server {
    pub memory: Arc<Memory>,
    pub records: crate::records::RecordClient,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Server {
    pub async fn start() -> Self {
        Self::with_clock(false).await
    }
    /// Use when the client under test uses an advancing wall clock.
    pub async fn start_realtime() -> Self {
        Self::with_clock(true).await
    }
    async fn with_clock(realtime: bool) -> Self {
        let memory = Arc::new(Memory {
            rows: Mutex::new(BTreeMap::new()),
            channels: Mutex::new(BTreeMap::new()),
            flows: Mutex::new(BTreeMap::new()),
            fault: Mutex::new(None),
            clock: Arc::new(AtomicI64::new(fixture::NOW)),
            realtime,
            unavailable_reads: AtomicUsize::new(0),
            unavailable_read_id: Mutex::new(None),
            hidden_reads: Mutex::new(None),
            interaction_reads: Mutex::new(BTreeMap::new()),
            flow_reads: Mutex::new(BTreeMap::new()),
            writes: AtomicUsize::new(0),
            delay_ms: AtomicUsize::new(0),
            after_write: Mutex::new(None),
            write_barrier: Mutex::new(None),
        });
        let app = Router::new()
            .route("/api/v1/gateway/channel-records/{id}", get(read_channel))
            .route("/api/v1/gateway/interaction-records", get(list))
            .route(
                "/api/v1/gateway/interaction-records/{id}",
                get(read).put(write).delete(delete),
            )
            .route(
                "/api/v1/gateway/whatsapp-flow-records",
                get(flow_records::list),
            )
            .route(
                "/api/v1/gateway/whatsapp-flow-records/{id}",
                get(flow_records::read).put(flow_records::write),
            )
            .with_state(memory.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let records = crate::records::RecordClient::new(
            &format!("http://{}", listener.local_addr().unwrap()),
            "record-fixture",
        )
        .unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            memory,
            records,
            task,
        }
    }
    pub fn store(&self) -> PlanStore {
        let mut store = PlanStore::new(self.records.clone(), Arc::new(fixture::keys()));
        let memory = self.memory.clone();
        store.clock = Arc::new(move || memory.now());
        store
    }
    pub fn fault(&self, id: String, store: bool, lose_read: bool) {
        self.fault_after(id, store, lose_read, 0);
    }
    pub fn synchronize_next_two_writes(&self) {
        *self.memory.write_barrier.lock().unwrap() =
            Some((Arc::new(tokio::sync::Barrier::new(2)), 2));
    }
    pub fn fault_after(&self, id: String, store: bool, lose_read: bool, skip: usize) {
        *self.memory.fault.lock().unwrap() = Some(Fault {
            id,
            store,
            lose_read,
            skip,
        });
    }
    pub fn change(&self, id: &str, mutate: impl FnOnce(&mut serde_json::Value)) {
        let mut rows = self.memory.rows.lock().unwrap();
        let row = rows.get_mut(id).unwrap();
        let opened = cmaeg_core::seal::open_interaction(&fixture::keys(), id, &row.blob).unwrap();
        let mut value = serde_json::from_slice(&opened.payload).unwrap();
        mutate(&mut value);
        row.blob = cmaeg_core::seal::seal_interaction(
            &fixture::keys(),
            id,
            &serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
    }
}
async fn read_channel(State(state): State<Arc<Memory>>, Path(id): Path<String>) -> Response {
    delay(&state).await;
    match state.channels.lock().unwrap().get(&id) {
        Some(row) => {
            Json(json!({"version":row.version,"blob":STANDARD.encode(&row.blob)})).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
#[derive(Deserialize)]
struct Put {
    owner: String,
    blob: String,
    expected_version: Option<u64>,
    expires_at: i64,
}
async fn write(
    State(state): State<Arc<Memory>>,
    Path(id): Path<String>,
    Json(input): Json<Put>,
) -> Response {
    delay(&state).await;
    let barrier = {
        let mut gate = state.write_barrier.lock().unwrap();
        if let Some((barrier, remaining)) = gate.as_mut() {
            let barrier = barrier.clone();
            *remaining -= 1;
            if *remaining == 0 {
                gate.take();
            }
            Some(barrier)
        } else {
            None
        }
    };
    if let Some(barrier) = barrier {
        barrier.wait().await;
    }
    let now = state.now();
    let Ok(blob) = STANDARD.decode(input.blob) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if blob.len() > 65536 || input.expires_at <= now || input.expires_at > now + RETENTION_SECONDS {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let fault = {
        let mut faults = state.fault.lock().unwrap();
        if faults
            .as_ref()
            .is_some_and(|fault| fault.id == id && fault.skip > 0)
        {
            faults.as_mut().unwrap().skip -= 1;
            None
        } else if faults.as_ref().is_some_and(|fault| fault.id == id) {
            faults.take()
        } else {
            None
        }
    };
    if fault.as_ref().is_some_and(|fault| !fault.store) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let version = {
        let mut rows = state.rows.lock().unwrap();
        let actual = rows.get(&id).map(|row| row.version);
        if actual != input.expected_version {
            return (
                StatusCode::CONFLICT,
                Json(json!({"actual":actual.unwrap_or(0)})),
            )
                .into_response();
        }
        let version = actual.unwrap_or(0) + 1;
        rows.insert(
            id,
            Row {
                owner: input.owner,
                blob,
                expiry: input.expires_at,
                version,
            },
        );
        version
    };
    state.writes.fetch_add(1, Ordering::SeqCst);
    let observe = state.after_write.lock().unwrap().take();
    if let Some(observe) = observe {
        observe();
    }
    if let Some(fault) = fault {
        if fault.lose_read {
            state.unavailable_reads.store(1, Ordering::SeqCst);
        }
        StatusCode::SERVICE_UNAVAILABLE.into_response()
    } else {
        Json(json!({"version":version})).into_response()
    }
}
async fn read(State(state): State<Arc<Memory>>, Path(id): Path<String>) -> Response {
    delay(&state).await;
    *state
        .interaction_reads
        .lock()
        .unwrap()
        .entry(id.clone())
        .or_default() += 1;
    let hidden = {
        let mut hidden = state.hidden_reads.lock().unwrap();
        hidden.as_mut().is_some_and(|(key, remaining)| {
            if key == &id && *remaining > 0 {
                *remaining -= 1;
                true
            } else {
                false
            }
        })
    };
    if hidden {
        return StatusCode::NOT_FOUND.into_response();
    }
    if state.unavailable_read_id.lock().unwrap().as_deref() == Some(&id) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if state
        .unavailable_reads
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| v.checked_sub(1))
        .is_ok()
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let rows = state.rows.lock().unwrap();
    match rows.get(&id).filter(|row| row.expiry > state.now()) {
        Some(row) => {
            Json(json!({"version":row.version,"blob":STANDARD.encode(&row.blob)})).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn delay(state: &Memory) {
    let millis = state.delay_ms.load(Ordering::SeqCst);
    if millis > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(millis as u64)).await;
    }
}
#[derive(Deserialize)]
struct Delete {
    expected_version: u64,
}
async fn delete(
    State(state): State<Arc<Memory>>,
    Path(id): Path<String>,
    Query(query): Query<Delete>,
) -> Response {
    let mut rows = state.rows.lock().unwrap();
    let Some(row) = rows.get(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if row.version != query.expected_version {
        return (StatusCode::CONFLICT, Json(json!({"actual":row.version}))).into_response();
    }
    rows.remove(&id);
    state.writes.fetch_add(1, Ordering::SeqCst);
    StatusCode::NO_CONTENT.into_response()
}
#[derive(Deserialize)]
struct List {
    owner: Option<String>,
    after: Option<String>,
    limit: usize,
}
async fn list(State(state): State<Arc<Memory>>, Query(query): Query<List>) -> Response {
    let now = state.now();
    let rows = state.rows.lock().unwrap();
    let items = rows
        .iter()
        .filter(|(id, row)| {
            row.expiry > now
                && query.owner.as_ref().is_none_or(|owner| *owner == row.owner)
                && query.after.as_ref().is_none_or(|after| *id > after)
        })
        .take(query.limit)
        .map(|(id, row)| json!({"record_id":id,"owner":row.owner,"version":row.version}))
        .collect::<Vec<_>>();
    Json(json!({"items":items})).into_response()
}

#[path = "test_server_flows.rs"]
mod flow_records;
