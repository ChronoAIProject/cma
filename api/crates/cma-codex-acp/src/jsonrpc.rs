use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

pub use cma_codex_acp::RpcId;
use cma_codex_acp::{classify_message, MessageKind};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, Mutex};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn already_initialized() -> Self {
        Self {
            code: -32603,
            message: "Internal error".into(),
            data: Some(json!({ "details": "Already initialized" })),
        }
    }

    pub fn session_not_found(session_id: &str) -> Self {
        Self {
            code: -32603,
            message: "Internal error".into(),
            data: Some(json!({ "details": format!("Session {session_id} not found") })),
        }
    }

    pub fn auth_required() -> Self {
        Self {
            code: -32000,
            message: "Authentication required".into(),
            data: None,
        }
    }

    pub fn invalid_params(details: impl Into<String>) -> Self {
        let details = details.into();
        Self {
            code: -32602,
            message: "Invalid params".into(),
            data: if details.is_empty() {
                None
            } else {
                Some(json!({ "details": details }))
            },
        }
    }

    pub fn invalid_request(details: impl Into<String>) -> Self {
        let details = details.into();
        Self {
            code: -32600,
            message: "Invalid request".into(),
            data: if details.is_empty() {
                None
            } else {
                Some(json!({ "details": details }))
            },
        }
    }

    pub fn method_not_found(method: &str) -> Self {
        Self {
            code: -32601,
            message: "Method not found".into(),
            data: Some(json!({ "method": method })),
        }
    }

    pub fn internal_error(details: impl Into<String>) -> Self {
        let details = details.into();
        Self {
            code: -32603,
            message: "Internal error".into(),
            data: if details.is_empty() {
                None
            } else {
                Some(json!({ "details": details }))
            },
        }
    }
}

#[derive(Debug, Clone)]
pub enum RpcMessage {
    Request {
        id: RpcId,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: RpcId,
        result: Option<Value>,
        error: Option<RpcError>,
    },
}

// formal: blocked — Decode the JSON frame before classifying it and construct the corresponding wire message. | decoded_frame_kind_preserves_the_id_and_method
pub fn parse_line(line: &str) -> Result<RpcMessage, RpcError> {
    let raw: Value = serde_json::from_str(line)
        .map_err(|e| RpcError::invalid_request(format!("Invalid JSON-RPC frame: {e}")))?;
    let Some(obj) = raw.as_object() else {
        return Err(RpcError::invalid_request(
            "JSON-RPC frame must be an object",
        ));
    };
    let id = match obj.get("id") {
        Some(v) if !v.is_null() => Some(
            serde_json::from_value::<RpcId>(v.clone())
                .map_err(|_| RpcError::invalid_request("Invalid JSON-RPC id"))?,
        ),
        _ => None,
    };
    let method = obj.get("method").and_then(Value::as_str);
    match classify_message(id, method) {
        MessageKind::Request(id, method) => Ok(RpcMessage::Request {
            id,
            method: method.to_owned(),
            params: obj.get("params").cloned().unwrap_or(Value::Null),
        }),
        MessageKind::Notification(method) => Ok(RpcMessage::Notification {
            method: method.to_owned(),
            params: obj.get("params").cloned().unwrap_or(Value::Null),
        }),
        MessageKind::Response(id) => {
            let error = match obj.get("error") {
                Some(v) if !v.is_null() => Some(
                    serde_json::from_value::<RpcError>(v.clone())
                        .unwrap_or_else(|_| RpcError::internal_error(v.to_string())),
                ),
                _ => None,
            };
            let result = obj.get("result").cloned();
            Ok(RpcMessage::Response { id, result, error })
        }
        MessageKind::MissingIdAndMethod => Err(RpcError::invalid_request(
            "JSON-RPC response missing id and method",
        )),
    }
}

pub fn session_failure_meta(turn_id: &str, title: &str, category: &str, severity: &str) -> Value {
    json!({
        "jetbrains": {
            "air": {
                "version": 1,
                "sessionFailure": {
                    "id": format!("{turn_id}:error"),
                    "revision": 1,
                    "severity": severity,
                    "category": category,
                    "title": title,
                    "actions": ["retry"]
                }
            }
        }
    })
}

type PendingMap = Arc<Mutex<HashMap<RpcId, oneshot::Sender<Result<Value, RpcError>>>>>;

#[derive(Clone)]
pub struct RpcPeer {
    tx: mpsc::UnboundedSender<String>,
    pending: PendingMap,
    next_id: Arc<AtomicI64>,
}

impl RpcPeer {
    pub fn new(tx: mpsc::UnboundedSender<String>) -> Self {
        Self {
            tx,
            pending: Arc::new(Mutex::new(HashMap::new())),
            next_id: Arc::new(AtomicI64::new(1)),
        }
    }

    pub fn spawn_line_writer<W: AsyncWrite + Unpin + Send + 'static>(
        mut writer: W,
    ) -> mpsc::UnboundedSender<String> {
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(mut line) = rx.recv().await {
                if !line.ends_with('\n') {
                    line.push('\n');
                }
                if writer.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                if writer.flush().await.is_err() {
                    break;
                }
            }
        });
        tx
    }

    fn send_raw(&self, frame: &Value) -> Result<(), RpcError> {
        let line = serde_json::to_string(frame)
            .map_err(|e| RpcError::internal_error(format!("JSON encode failed: {e}")))?;
        self.tx
            .send(line)
            .map_err(|_| RpcError::internal_error("RPC transport closed"))
    }

    fn request_frame(&self, method: &str, params: Value) -> (RpcId, Value) {
        let id = RpcId::Int(self.next_id.fetch_add(1, Ordering::Relaxed));
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        (id, frame)
    }

    pub fn send_unobserved_request(&self, method: &str, params: Value) -> Result<(), RpcError> {
        let (_, frame) = self.request_frame(method, params);
        self.send_raw(&frame)
    }

    pub async fn send_request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let (id, frame) = self.request_frame(method, params);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), tx);
        if let Err(err) = self.send_raw(&frame) {
            self.pending.lock().await.remove(&id);
            return Err(err);
        }
        rx.await
            .map_err(|_| RpcError::internal_error(format!("RPC request closed: {method}")))?
    }

    pub fn send_notification(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.send_raw(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params
        }))
    }

    pub fn send_response(&self, id: RpcId, result: Value) {
        let _ = self.send_raw(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        }));
    }

    pub fn send_error(&self, id: RpcId, error: RpcError) {
        let _ = self.send_raw(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": error
        }));
    }

    pub async fn resolve_response(
        &self,
        id: RpcId,
        result: Option<Value>,
        error: Option<RpcError>,
    ) -> bool {
        let waiter = self.pending.lock().await.remove(&id);
        let Some(tx) = waiter else {
            return false;
        };
        let outcome = match error {
            Some(err) => Err(err),
            None => Ok(result.unwrap_or(Value::Null)),
        };
        let _ = tx.send(outcome);
        true
    }

    pub async fn fail_all_pending(&self, reason: &str) {
        let mut guard = self.pending.lock().await;
        for (_, tx) in guard.drain() {
            let _ = tx.send(Err(RpcError::internal_error(reason)));
        }
    }
}
