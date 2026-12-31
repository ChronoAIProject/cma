use cma_codex_acp::{
    init_can_read, init_finished, init_process, init_should_queue, purge_completed_persist,
    session_close_identity, session_generation_after_close, session_list_title,
    wait_for_persist_flush, InitPhase,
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
    // formal: core — Update the watch channel only for an eligible startup phase. | session_rules::init_should_queue
    pub(crate) fn mark_initialize_queued(&self) {
        self.init_state.send_if_modified(|state| {
            if init_should_queue(state) {
                *state = InitState::Starting;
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

    pub async fn require_codex(&self) -> Result<Arc<CodexProc>, RpcError> {
        if let Some(codex) = self.codex.lock().await.clone() {
            return Ok(codex);
        }
        let mut rx = self.init_state.subscribe();
        let state = rx
            .wait_for(init_can_read)
            .await
            .map_err(|_| RpcError::internal_error("Bridge has not been initialized"))?
            .clone();
        init_process(state)
            .ok_or_else(|| RpcError::internal_error("Bridge has not been initialized"))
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
            if let Err(err) = codex.initialize().await {
                state.codex_alive.store(false, Ordering::SeqCst);
                return Err(err);
            }
            Ok(codex)
        });
        *self.eager_codex.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
    }

    pub(super) async fn ensure_codex_initialized(
        self: &Arc<Self>,
    ) -> Result<Arc<CodexProc>, RpcError> {
        let eager = self
            .eager_codex
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let codex = if let Some(handle) = eager {
            handle.await.map_err(|e| {
                RpcError::internal_error(format!("codex startup task failed: {e}"))
            })??
        } else {
            let (on_notif, on_req, on_exit) = self.codex_handlers();
            let factory = self.codex_factory.lock().await.take();
            let codex = match factory {
                Some(build) => build(on_notif, on_req, on_exit),
                None => CodexProc::spawn(on_notif, on_req, on_exit)?,
            };
            self.codex_alive.store(codex.is_alive(), Ordering::SeqCst);
            if let Err(err) = codex.initialize().await {
                self.codex_alive.store(false, Ordering::SeqCst);
                return Err(err);
            }
            codex
        };
        *self.codex.lock().await = Some(Arc::clone(&codex));
        Ok(codex)
    }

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
            let _ = codex
                .send_request(
                    "thread/name/set",
                    json!({ "threadId": thread_id, "name": "New Agent" }),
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

    pub async fn await_pending_persist(&self, session_id: &str) {
        let rx = self
            .pending_persists
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .cloned();
        if let Some(mut rx) = rx {
            let _ = rx.wait_for(|done| *done).await;
        }
    }

    // formal: core — Wait within the existing deadline only when persist receivers are present. | session_notification::wait_for_persist_flush
    pub async fn flush_all_pending_persists(&self) {
        let rxs: Vec<watch::Receiver<bool>> = self
            .pending_persists
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        if !wait_for_persist_flush(rxs.len()) {
            return;
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            for mut rx in rxs {
                let _ = rx.wait_for(|done| *done).await;
            }
        })
        .await;
    }

    pub async fn handle_session_close(&self, params: &Value) -> Result<Value, RpcError> {
        let session_id = session_close_identity(params.get("sessionId").and_then(Value::as_str))
            .map_err(RpcError::invalid_params)?;
        self.begin_close_fence(session_id);
        self.open_completion.retire(session_id);
        {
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
            *generation =
                session_generation_after_close(*generation).unwrap_or_else(|| *generation + 1);
        }
        self.await_pending_persist(session_id).await;
        self.suppress_placeholder_name
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id);
        if let Ok(codex) = self.require_codex().await {
            let _ = codex
                .send_request("thread/unsubscribe", json!({ "threadId": session_id }))
                .await;
        }
        self.end_close_fence(session_id);
        Ok(json!({}))
    }

    pub async fn handle_session_list(&self, params: &Value) -> Result<Value, RpcError> {
        let codex = self.require_codex().await?;
        let mut req = Map::new();
        if let Some(cursor) = params.get("cursor").and_then(Value::as_str) {
            req.insert("cursor".into(), Value::String(cursor.to_owned()));
        }
        let resp = codex
            .send_request("thread/list", Value::Object(req))
            .await?;
        let sessions: Vec<Value> = resp
            .get("data")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let id = item.get("id").and_then(Value::as_str)?;
                        let mut obj = Map::new();
                        obj.insert("sessionId".into(), Value::String(id.to_owned()));
                        if let Some(cwd) = item.get("cwd") {
                            obj.insert("cwd".into(), cwd.clone());
                        }
                        if let Some(title) =
                            session_list_title(item.get("name"), item.get("preview"))
                        {
                            obj.insert("title".into(), title.clone());
                        }
                        if let Some(updated) = item.get("updatedAt") {
                            obj.insert("updatedAt".into(), updated.clone());
                        }
                        Some(Value::Object(obj))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut out = Map::new();
        out.insert("sessions".into(), Value::Array(sessions));
        if let Some(next) = resp.get("nextCursor").filter(|v| !v.is_null()) {
            out.insert("nextCursor".into(), next.clone());
        }
        Ok(Value::Object(out))
    }
}
