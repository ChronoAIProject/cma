use cma_codex_acp::{
    close_unsubscribe, completed_startup, init_can_read, init_finished, persist_flush_budget,
    persist_request, persist_wait, process_factory, process_publication, process_read,
    process_start, purge_completed_persist, queue_start, session_close_identity,
    session_close_steps, session_generation_after_close, session_list_cursor, session_list_entry,
    session_list_query, session_list_rows, InitPhase, ListCursor, PersistWait, ProcessFactory,
    ProcessRead, ProcessStart, SessionCloseStep, UNINITIALIZED_PROCESS,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use tokio::sync::watch;

use crate::codex_proc::{CodexProc, ExitHandler, NotificationHandler, ServerRequestHandler};
use crate::jsonrpc::RpcError;
use crate::session::BridgeState;

pub(super) type InitState = InitPhase<Arc<CodexProc>>;

impl BridgeState {
    // formal: core — Apply the queued phase under the watch channel lock. | lifecycle_rules::queue_start
    pub(crate) fn mark_initialize_queued(&self) {
        self.init_state.send_if_modified(|state| {
            if let Some(next) = queue_start(state) {
                *state = next;
                true
            } else {
                false
            }
        });
    }

    // formal: core — Publish the checked outcome of native startup to the watch channel. | session_rules::init_finished
    pub(super) fn finish_initialize(&self, outcome: Result<Arc<CodexProc>, ()>) {
        self.init_state.send_replace(init_finished(outcome));
    }

    // formal: core — Read the cache first, then observe the checked watch state. | lifecycle_rules::process_read
    pub async fn require_codex(&self) -> Result<Arc<CodexProc>, RpcError> {
        if let ProcessRead::Cached(codex) = process_read(self.codex.lock().await.clone()) {
            return Ok(codex);
        }
        let mut rx = self.init_state.subscribe();
        let state = rx
            .wait_for(init_can_read)
            .await
            .map_err(|_| RpcError::internal_error(UNINITIALIZED_PROCESS))?
            .clone();
        completed_startup(state).map_err(RpcError::internal_error)
    }

    fn codex_handlers(
        self: &Arc<Self>,
    ) -> (NotificationHandler, ServerRequestHandler, ExitHandler) {
        let st_notif = Arc::clone(self);
        let st_req = Arc::clone(self);
        let st_exit = Arc::clone(self);
        (
            Arc::new(move |n| st_notif.on_codex_notification(n)),
            Arc::new(move |r| st_req.on_codex_server_request(r)),
            Arc::new(move || st_exit.on_codex_exit()),
        )
    }

    pub(crate) fn start_eager_codex(self: &Arc<Self>) {
        let (on_notif, on_req, on_exit) = self.codex_handlers();
        let spawned = CodexProc::spawn(on_notif, on_req, on_exit);
        let state = Arc::clone(self);
        let handle = tokio::spawn(async move {
            let codex = spawned?;
            state.codex_alive.store(codex.is_alive(), Ordering::SeqCst);
            if let Some(err) = process_publication(codex.initialize().await) {
                state.codex_alive.store(false, Ordering::SeqCst);
                return Err(err);
            }
            Ok(codex)
        });
        *self.eager_codex.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
    }

    // formal: core — Apply the eager-task and fallback factory plans before publishing the process. | lifecycle_rules::process_start
    pub(super) async fn ensure_codex_initialized(
        self: &Arc<Self>,
    ) -> Result<Arc<CodexProc>, RpcError> {
        let eager = self
            .eager_codex
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let codex = match process_start(eager) {
            ProcessStart::Join(handle) => handle.await.map_err(|e| {
                RpcError::internal_error(format!("codex startup task failed: {e}"))
            })??,
            ProcessStart::Start => {
                let (on_notif, on_req, on_exit) = self.codex_handlers();
                let factory = self.codex_factory.lock().await.take();
                let codex = match process_factory(factory) {
                    ProcessFactory::Injected(build) => build(on_notif, on_req, on_exit),
                    ProcessFactory::Native => CodexProc::spawn(on_notif, on_req, on_exit)?,
                };
                self.codex_alive.store(codex.is_alive(), Ordering::SeqCst);
                if let Some(err) = process_publication(codex.initialize().await) {
                    self.codex_alive.store(false, Ordering::SeqCst);
                    return Err(err);
                }
                codex
            }
        };
        *self.codex.lock().await = Some(Arc::clone(&codex));
        Ok(codex)
    }

    // formal: core — Use the checked wire request and reap only a completed receiver. | lifecycle_rules::persist_request
    pub(super) fn spawn_deferred_empty_persist(
        self: &Arc<Self>,
        codex: Arc<CodexProc>,
        thread_id: String,
    ) {
        self.suppress_placeholder_name
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(thread_id.clone());
        let (tx, rx) = watch::channel(false);
        self.pending_persists
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(thread_id.clone(), rx);
        let state = Arc::clone(self);
        tokio::spawn(async move {
            let request = persist_request(&thread_id);
            let _ = codex
                .send_request(
                    request.method,
                    json!({ "threadId": request.session, "name": request.placeholder }),
                )
                .await;
            let _ = tx.send(true);
            let mut map = state
                .pending_persists
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if purge_completed_persist(map.get(&thread_id).map(|r| *r.borrow())) {
                map.remove(&thread_id);
            }
        });
    }

    // formal: core — Observe only the receiver bound to this session and wait as directed. | lifecycle_rules::persist_wait
    pub async fn await_pending_persist(&self, session_id: &str) {
        let rx = self
            .pending_persists
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .cloned();
        if let PersistWait::Watch(mut rx) = persist_wait(rx) {
            let _ = rx.wait_for(|done| *done).await;
        }
    }

    // formal: core — Wait within the existing deadline only when persist receivers are present. | lifecycle_rules::persist_flush_budget
    pub async fn flush_all_pending_persists(&self) {
        let rxs: Vec<watch::Receiver<bool>> = self
            .pending_persists
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        let Some(seconds) = persist_flush_budget(rxs.len()) else {
            return;
        };
        let _ = tokio::time::timeout(Duration::from_secs(seconds), async {
            for mut rx in rxs {
                let _ = rx.wait_for(|done| *done).await;
            }
        })
        .await;
    }

    // formal: core — Apply the ordered close steps to the exact requested session. | lifecycle_rules::session_close_steps
    pub async fn handle_session_close(&self, params: &Value) -> Result<Value, RpcError> {
        let session_id = session_close_identity(params.get("sessionId").and_then(Value::as_str))
            .map_err(RpcError::invalid_params)?;
        for step in session_close_steps() {
            match step {
                SessionCloseStep::Fence => self.begin_close_fence(session_id),
                SessionCloseStep::RetireOpen => self.open_completion.retire(session_id),
                SessionCloseStep::RemoveSession => {
                    self.sessions
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(session_id);
                    let mut gens = self
                        .session_generations
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    let generation = gens.entry(session_id.to_owned()).or_insert(0);
                    // Keep the original profile-dependent overflow behavior.
                    *generation = session_generation_after_close(*generation)
                        .unwrap_or_else(|| *generation + 1);
                }
                SessionCloseStep::AwaitPersist => self.await_pending_persist(session_id).await,
                SessionCloseStep::RemovePlaceholder => {
                    self.suppress_placeholder_name
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(session_id);
                }
                SessionCloseStep::Unsubscribe => {
                    if let Some(request) = close_unsubscribe(self.require_codex().await, session_id)
                    {
                        let _ = request
                            .process
                            .send_request(request.method, json!({ "threadId": request.session }))
                            .await;
                    }
                }
                SessionCloseStep::ReleaseFence => self.end_close_fence(session_id),
            }
        }
        Ok(json!({}))
    }

    // formal: core — Send the checked cursor and encode the exact returned session fields. | lifecycle_rules::session_list_entry
    pub async fn handle_session_list(&self, params: &Value) -> Result<Value, RpcError> {
        let codex = self.require_codex().await?;
        let query = session_list_query(params.get("cursor").and_then(Value::as_str));
        let mut req = Map::new();
        if let Some(cursor) = query.cursor {
            req.insert("cursor".into(), Value::String(cursor.to_owned()));
        }
        let resp = codex.send_request(query.method, Value::Object(req)).await?;
        let rows = session_list_rows(
            resp.get("data")
                .and_then(Value::as_array)
                .map(Vec::as_slice),
        );
        let sessions = rows
            .iter()
            .filter_map(|item| {
                let entry = session_list_entry(
                    item.get("id").and_then(Value::as_str),
                    item.get("cwd"),
                    item.get("name"),
                    item.get("preview"),
                    item.get("updatedAt"),
                )?;
                let mut obj = Map::new();
                obj.insert("sessionId".into(), Value::String(entry.id.to_owned()));
                if let Some(cwd) = entry.cwd {
                    obj.insert("cwd".into(), cwd.clone());
                }
                if let Some(title) = entry.title {
                    obj.insert("title".into(), title.clone());
                }
                if let Some(updated) = entry.updated {
                    obj.insert("updatedAt".into(), updated.clone());
                }
                Some(Value::Object(obj))
            })
            .collect();
        let mut out = Map::new();
        out.insert("sessions".into(), Value::Array(sessions));
        let cursor = match resp.get("nextCursor") {
            None => ListCursor::Absent,
            Some(Value::Null) => ListCursor::Null,
            Some(cursor) => ListCursor::Present(cursor),
        };
        if let Some(next) = session_list_cursor(cursor) {
            out.insert("nextCursor".into(), next.clone());
        }
        Ok(Value::Object(out))
    }
}
