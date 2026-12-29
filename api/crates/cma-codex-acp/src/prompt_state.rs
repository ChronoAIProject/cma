use std::collections::{HashMap, HashSet};
use std::env;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use cma_codex_acp::{
    matches_bound_turn, matching_fence, plan_stop, route_prompt_frame, FenceTarget,
    PromptBufferBytes, PromptRoute, StopPlan,
};
use serde_json::{json, Value};

use crate::codex_proc::{CodexNotification, CodexProc};
use crate::jsonrpc::RpcError;

pub const SESSION_METHODS: &[&str] = &[
    "account/rateLimits/updated",
    "configWarning",
    "deprecationNotice",
    "fuzzyFileSearch/sessionCompleted",
    "fuzzyFileSearch/sessionUpdated",
    "serverRequest/resolved",
    "thread/archived",
    "thread/closed",
    "thread/goal/cleared",
    "thread/goal/updated",
    "thread/name/updated",
    "thread/settings/updated",
    "thread/status/changed",
    "thread/unarchived",
    "warning",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnIdentity {
    pub thread_id: Option<String>,
    pub turn_id: Option<String>,
}

pub fn extract_turn_routing(params: &Value) -> TurnIdentity {
    let thread_id = params
        .get("threadId")
        .or_else(|| params.pointer("/thread/id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let turn_id = params
        .get("turnId")
        .or_else(|| params.pointer("/turn/id"))
        .or_else(|| params.pointer("/item/turnId"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    TurnIdentity { thread_id, turn_id }
}

pub struct PromptOutputBuffer {
    pending: Vec<(TurnIdentity, CodexNotification)>,
    bytes: PromptBufferBytes,
    bound_turn: Option<(String, String)>,
    awaiting_start: bool,
    overflowed: bool,
}

impl PromptOutputBuffer {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
            bytes: PromptBufferBytes::empty(),
            bound_turn: None,
            awaiting_start: true,
            overflowed: false,
        }
    }

    // formal: blocked — Route a notification and update the buffer without releasing stale turn output. | prompt_buffer_routing_and_limits
    pub fn route(&mut self, notif: CodexNotification) -> Vec<CodexNotification> {
        let identity = extract_turn_routing(&notif.params);
        let bound_matches = self.bound_turn.as_ref().map(|(thread, turn)| {
            matches_bound_turn(
                (identity.thread_id.as_deref(), identity.turn_id.as_deref()),
                (thread, turn),
            )
        });
        match route_prompt_frame(
            identity.turn_id.is_none() && SESSION_METHODS.contains(&notif.method.as_str()),
            identity.thread_id.is_some() && identity.turn_id.is_some(),
            bound_matches,
            self.awaiting_start,
            self.overflowed,
        ) {
            PromptRoute::Forward => return vec![notif],
            PromptRoute::Drop => return Vec::new(),
            PromptRoute::Buffer => (),
        }
        let frame_bytes =
            serde_json::to_vec(&notif.params).map_or(0, |v| v.len()) + notif.method.len();
        let Some(bytes) = self.bytes.admit_frame(self.pending.len(), frame_bytes) else {
            self.pending.clear();
            self.bytes = PromptBufferBytes::empty();
            self.overflowed = true;
            return Vec::new();
        };
        self.bytes = bytes;
        self.pending.push((identity, notif));
        Vec::new()
    }

    pub fn bind(&mut self, thread_id: &str, turn_id: &str) -> Vec<CodexNotification> {
        if !self.awaiting_start {
            return Vec::new();
        }
        self.awaiting_start = false;
        self.bound_turn = Some((thread_id.to_owned(), turn_id.to_owned()));
        let frames = std::mem::take(&mut self.pending);
        self.bytes = PromptBufferBytes::empty();
        frames
            .into_iter()
            .filter(|(id, _)| {
                matches_bound_turn(
                    (id.thread_id.as_deref(), id.turn_id.as_deref()),
                    (thread_id, turn_id),
                )
            })
            .map(|(_, notif)| notif)
            .collect()
    }

    pub fn has_lost_output(&self) -> bool {
        self.overflowed
    }

    pub fn close(&mut self) {
        self.awaiting_start = false;
        self.bound_turn = None;
        self.pending.clear();
        self.bytes = PromptBufferBytes::empty();
    }
}

#[derive(Debug, Clone)]
pub struct BoundTarget {
    pub thread_id: String,
    pub turn_id: String,
    pub listener_incarnation: String,
    pub dispatch_sequence: u32,
    pub dispatch_key: String,
}

struct StopEntry {
    target: BoundTarget,
    receipt: Option<String>,
    fenced: bool,
}

pub struct StopCoordinator {
    enabled_stop: bool,
    enabled_seal: bool,
    sequence: AtomicU32,
    turns: StdMutex<HashMap<String, StopEntry>>,
}

impl StopCoordinator {
    pub fn from_env() -> Arc<Self> {
        Self::new(
            env::var("CHRONO_CODEX_EXACT_TURN_STOP_V1").as_deref() == Ok("1"),
            env::var("CHRONO_CODEX_EXACT_TURN_SEAL_V1").as_deref() == Ok("1"),
        )
    }

    pub fn new(enabled_stop: bool, enabled_seal: bool) -> Arc<Self> {
        Arc::new(Self {
            enabled_stop,
            enabled_seal,
            sequence: AtomicU32::new(0),
            turns: StdMutex::new(HashMap::new()),
        })
    }

    pub fn stop_enabled(&self) -> bool {
        self.enabled_stop
    }

    pub fn next_sequence(&self) -> Result<u32, RpcError> {
        let prev = self.sequence.fetch_add(1, Ordering::SeqCst);
        if prev == u32::MAX {
            return Err(RpcError::internal_error(
                "Native dispatch sequence exhausted",
            ));
        }
        Ok(prev + 1)
    }

    pub fn bind(&self, target: BoundTarget) {
        if !self.enabled_seal {
            return;
        }
        let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        turns.insert(
            target.thread_id.clone(),
            StopEntry {
                target,
                receipt: None,
                fenced: false,
            },
        );
    }

    pub fn release(&self, thread_id: &str, turn_id: &str) {
        let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        if turns
            .get(thread_id)
            .is_some_and(|e| e.target.turn_id == turn_id)
        {
            turns.remove(thread_id);
        }
    }

    pub async fn stop(
        &self,
        codex: &CodexProc,
        thread_id: &str,
        turn_id: &str,
        dispatch_key: &str,
        receipt: &str,
    ) -> Value {
        if !is_valid_receipt(receipt) {
            return json!({ "status": "hold" });
        }
        let target = {
            let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = turns.get_mut(thread_id) else {
                return json!({ "status": "hold" });
            };
            match plan_stop(
                &entry.target.turn_id,
                &entry.target.dispatch_key,
                entry.fenced,
                entry.receipt.as_deref(),
                turn_id,
                dispatch_key,
                receipt,
            ) {
                StopPlan::Hold => return json!({ "status": "hold" }),
                StopPlan::Pending => return json!({ "status": "pending" }),
                StopPlan::Dispatch(receipt) => {
                    entry.receipt = Some(receipt.to_owned());
                    entry.target.clone()
                }
            }
        };
        match codex
            .send_request(
                "turn/stopAndSeal",
                json!({
                    "threadId": target.thread_id,
                    "turnId": target.turn_id,
                    "listenerIncarnation": target.listener_incarnation,
                    "dispatchSequence": target.dispatch_sequence,
                    "dispatchKey": target.dispatch_key
                }),
            )
            .await
        {
            Ok(resp) => match resp.get("status").and_then(Value::as_str) {
                Some("pending") => json!({ "status": "pending" }),
                Some("canonical") => json!({ "status": "canonical" }),
                _ => json!({ "status": "hold" }),
            },
            Err(_) => json!({ "status": "hold" }),
        }
    }

    pub fn accept_fence(&self, fence: &Value) -> Option<Value> {
        if fence.get("status").and_then(Value::as_str) != Some("stoppedWithoutCanonical") {
            return None;
        }
        let thread_id = fence.get("threadId").and_then(Value::as_str)?;
        let turn_id = fence.get("turnId").and_then(Value::as_str)?;
        let incarnation = fence.get("listenerIncarnation").and_then(Value::as_str)?;
        let seq = fence.get("dispatchSequence").and_then(Value::as_u64)?;
        let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        let entry = turns.get_mut(thread_id)?;
        let receipt = matching_fence(
            FenceTarget {
                turn: &entry.target.turn_id,
                incarnation: &entry.target.listener_incarnation,
                sequence: u64::from(entry.target.dispatch_sequence),
            },
            FenceTarget {
                turn: turn_id,
                incarnation,
                sequence: seq,
            },
            entry.fenced,
            entry.receipt.as_deref(),
        )?;
        entry.fenced = true;
        Some(json!({
            "version": 1,
            "threadId": entry.target.thread_id,
            "turnId": entry.target.turn_id,
            "listenerIncarnation": entry.target.listener_incarnation,
            "dispatchSequence": entry.target.dispatch_sequence,
            "dispatchKey": entry.target.dispatch_key,
            "receipt": receipt
        }))
    }
}

pub use cma_codex_acp::{is_valid_dispatch_key, is_valid_receipt};

#[allow(dead_code)]
pub fn session_methods_set() -> HashSet<&'static str> {
    SESSION_METHODS.iter().copied().collect()
}

pub fn convert_prompt_blocks(blocks: &[Value], skills: Vec<Value>) -> Vec<Value> {
    let mut input = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str).unwrap_or("") {
            "text" => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    input.push(json!({ "type": "text", "text": text }));
                }
            }
            "image" => {
                if let (Some(data), Some(mime)) = (
                    block.get("data").and_then(Value::as_str),
                    block.get("mimeType").and_then(Value::as_str),
                ) {
                    input.push(json!({
                        "type": "image",
                        "url": format!("data:{mime};base64,{data}")
                    }));
                }
            }
            "resource_link" => {
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("resource");
                if let Some(uri) = block.get("uri").and_then(Value::as_str) {
                    input.push(json!({ "type": "text", "text": format!("[{name}]({uri})") }));
                }
            }
            "resource" => {
                if let Some(text) = block.pointer("/resource/text").and_then(Value::as_str) {
                    input.push(json!({ "type": "text", "text": text }));
                }
            }
            _ => {}
        }
    }
    input.extend(skills);
    input
}

pub fn plain_prompt_text(blocks: &[Value]) -> String {
    blocks
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|b| b.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn maybe_publish_prompt_title(
    state: &crate::session::BridgeState,
    session_id: &str,
    prompt_text: &str,
) {
    let Some(title) = crate::projection::normalize_session_title(prompt_text) else {
        return;
    };
    let mut sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = sessions.get_mut(session_id) else {
        return;
    };
    if s.has_title {
        return;
    }
    s.has_title = true;
    drop(sessions);
    let update = crate::projection::runtime_metadata_update(
        Some(&title),
        None,
        Some(&title),
        Some("prompt_preview"),
        Some(prompt_text),
        Some("current"),
    );
    let _ = state.client.send_notification(
        "session/update",
        json!({ "sessionId": session_id, "update": update }),
    );
}

pub fn handle_cancel(state: &std::sync::Arc<crate::session::BridgeState>, params: &Value) {
    let Some(session_id) = params.get("sessionId").and_then(Value::as_str) else {
        return;
    };
    // Capture the exact turn in input order, before yielding to another prompt.
    let Some(tid) = state.prompts.mark_cancelled(session_id) else {
        return;
    };
    let state = Arc::clone(state);
    let session_id = session_id.to_owned();
    tokio::spawn(async move {
        let Ok(codex) = state.require_codex().await else {
            return;
        };
        codex.interrupt_turn(&session_id, &tid);
    });
}

pub async fn handle_steer(
    state: &std::sync::Arc<crate::session::BridgeState>,
    params: &Value,
) -> Result<Value, RpcError> {
    if params.get("action").and_then(Value::as_str) == Some("support") {
        return Ok(json!({ "supported": true, "version": 1 }));
    }
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("cma/steer requires sessionId"))?;
    let blocks = params
        .get("prompt")
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError::invalid_params("cma/steer requires prompt"))?;
    state.ensure_session_accessible(session_id)?;
    let turn_id = state
        .prompts
        .steerable_turn_id(session_id)
        .filter(|_| !state.is_session_closing(session_id))
        .ok_or_else(|| RpcError::invalid_request("The target turn is no longer active"))?;
    let codex = state.require_codex().await?;
    codex
        .send_request(
            "turn/steer",
            json!({
                "threadId": session_id,
                "expectedTurnId": turn_id,
                "input": convert_prompt_blocks(blocks, Vec::new())
            }),
        )
        .await?;
    Ok(json!({ "injected": true, "sessionId": session_id }))
}

pub async fn handle_stop_exact_turn(
    state: &std::sync::Arc<crate::session::BridgeState>,
    params: &Value,
) {
    let (Some(sid), Some(key), Some(receipt)) = (
        params.get("sessionId").and_then(Value::as_str),
        params.get("dispatchKey").and_then(Value::as_str),
        params.get("receipt").and_then(Value::as_str),
    ) else {
        return;
    };
    let Some(turn_id) = state.prompts.stop_target_for(sid) else {
        return;
    };
    if let Ok(codex) = state.require_codex().await {
        let _ = state
            .prompts
            .stop_coordinator()
            .stop(&codex, sid, &turn_id, key, receipt)
            .await;
    }
}
