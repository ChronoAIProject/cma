use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use tokio::sync::watch;

use crate::codex_proc::CodexProc;
use crate::jsonrpc::RpcError;
use crate::session::BridgeState;

impl BridgeState {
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
            if map.get(&thread_id).is_some_and(|r| *r.borrow()) {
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

    pub async fn flush_all_pending_persists(&self) {
        let rxs: Vec<watch::Receiver<bool>> = self
            .pending_persists
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        if rxs.is_empty() {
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
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("session/close requires sessionId"))?;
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
            *gens.entry(session_id.to_owned()).or_insert(0) += 1;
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
                        if let Some(title) = item.get("name").or_else(|| item.get("preview")) {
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
