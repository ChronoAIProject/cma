#[path = "prompt_state.rs"]
mod state;

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex as StdMutex};

use cma_codex_acp::{plan_exact_prompt_stop, ExactPromptStop};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::codex_proc::{CodexNotification, CodexProc};
use crate::commands::{
    extract_skill_inputs, fetch_enabled_skills, handle_slash_command, SlashAction,
};
use crate::jsonrpc::{session_failure_meta, RpcError, RpcId, RpcPeer};
use crate::projection::{project_notification, TurnProjectionState};
use crate::session::BridgeState;

#[cfg(test)]
pub use state::is_valid_receipt;
use state::maybe_publish_prompt_title;
pub use state::{
    convert_prompt_blocks, extract_turn_routing, handle_cancel, handle_steer,
    handle_stop_exact_turn, is_valid_dispatch_key, plain_prompt_text, BoundTarget,
    PromptOutputBuffer, StopCoordinator,
};

#[derive(Debug)]
pub enum TurnResolution {
    Completed(Value),
    AdministrativeStop(Value),
}

struct ActivePrompt {
    request_id: RpcId,
    session_id: String,
    turn_id: Option<String>,
    cancelled: bool,
    projection_failed: bool,
    last_error: Option<String>,
    buffer: PromptOutputBuffer,
    projection: TurnProjectionState,
    completion: Option<oneshot::Sender<TurnResolution>>,
}

pub struct PromptManager {
    active: StdMutex<HashMap<String, ActivePrompt>>,
    stop_coordinator: Arc<StopCoordinator>,
}

impl PromptManager {
    pub fn new(stop_coordinator: Arc<StopCoordinator>) -> Arc<Self> {
        Arc::new(Self {
            active: StdMutex::new(HashMap::new()),
            stop_coordinator,
        })
    }

    pub fn stop_coordinator(&self) -> &Arc<StopCoordinator> {
        &self.stop_coordinator
    }

    pub fn has_active(&self, session_id: &str) -> bool {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(session_id)
    }

    pub fn steerable_turn_id(&self, session_id: &str) -> Option<String> {
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let active = guard.get(session_id)?;
        (!active.cancelled)
            .then(|| active.turn_id.clone())
            .flatten()
    }

    pub fn on_codex_notification(&self, client: &RpcPeer, notif: CodexNotification) {
        if notif.method == "turn/stopFence" {
            if let Some(fence) = self.stop_coordinator.accept_fence(&notif.params) {
                if let Some(tid) = fence.get("threadId").and_then(Value::as_str) {
                    let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(active) = guard.get_mut(tid) {
                        if active.turn_id.as_deref() != fence.get("turnId").and_then(Value::as_str)
                        {
                            return;
                        }
                        if let Some(tx) = active.completion.take() {
                            let _ = tx.send(TurnResolution::AdministrativeStop(fence));
                        }
                    }
                }
            }
            return;
        }
        let routing = extract_turn_routing(&notif.params);
        let Some(thread_id) = routing.thread_id.clone() else {
            return;
        };
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = guard.get_mut(&thread_id) {
            for event in active.buffer.route(notif) {
                Self::deliver_event(client, active, &event);
            }
        } else if matches!(
            notif.method.as_str(),
            "thread/name/updated"
                | "thread/settings/updated"
                | "thread/goal/updated"
                | "thread/goal/cleared"
                | "thread/tokenUsage/updated"
        ) {
            let mut tmp = TurnProjectionState::default();
            for update in project_notification(&notif.method, &notif.params, &mut tmp) {
                let _ = client.send_notification(
                    "session/update",
                    json!({ "sessionId": thread_id, "update": update }),
                );
            }
        }
    }

    fn deliver_event(client: &RpcPeer, active: &mut ActivePrompt, notif: &CodexNotification) {
        match notif.method.as_str() {
            "turn/completed" => {
                let turn = notif
                    .params
                    .get("turn")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if let Some(tx) = active.completion.take() {
                    let _ = tx.send(TurnResolution::Completed(turn));
                }
            }
            "error" => {
                if let Some(msg) = notif
                    .params
                    .pointer("/error/message")
                    .or_else(|| notif.params.get("message"))
                    .and_then(Value::as_str)
                {
                    active.last_error = Some(msg.to_owned());
                }
            }
            _ => {
                let updates =
                    project_notification(&notif.method, &notif.params, &mut active.projection);
                for update in updates {
                    if client
                        .send_notification(
                            "session/update",
                            json!({ "sessionId": active.session_id, "update": update }),
                        )
                        .is_err()
                    {
                        active.projection_failed = true;
                    }
                }
            }
        }
    }

    pub fn bind_turn(
        &self,
        client: &RpcPeer,
        session_id: &str,
        turn_id: &str,
    ) -> bool {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = guard.get_mut(session_id) else {
            return false;
        };
        active.turn_id = Some(turn_id.to_owned());
        for event in active.buffer.bind(session_id, turn_id) {
            Self::deliver_event(client, active, &event);
        }
        active.cancelled && active.completion.is_some()
    }

    pub fn mark_cancelled(&self, session_id: &str) -> Option<String> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let active = guard.get_mut(session_id)?;
        if active.cancelled || active.completion.is_none() {
            return None;
        }
        active.cancelled = true;
        active.turn_id.clone()
    }

    // formal: blocked — Look up and mark the exact prompt under one mutex. | Standard mutex and prompt state | The proved plan uses the original request key and actual sealing binding. | tests::cancel_tests::exact_stop_ignores_replays_and_other_prompts
    pub fn take_exact_stop(&self, session_id: &str, key: &str) -> (ExactPromptStop, Option<String>) {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let Some(active) = guard.get_mut(session_id) else {
            return (ExactPromptStop::Hold, None);
        };
        let plan = plan_exact_prompt_stop(
            active.request_id.as_str(),
            key,
            active.completion.is_some(),
            self.stop_coordinator.has_binding(session_id),
            active.cancelled,
        );
        if plan == ExactPromptStop::Cancel {
            active.cancelled = true;
        }
        (plan, active.turn_id.clone())
    }

    pub fn fail_all(&self, reason: &str) {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        for (_, mut active) in guard.drain() {
            active.buffer.close();
            if let Some(tx) = active.completion.take() {
                let _ = tx.send(TurnResolution::Completed(json!({
                    "status": "failed", "error": { "message": reason }
                })));
            }
        }
    }
}

/// Reserve the session before scheduling setup. A following cancel can arrive
/// before model configuration, skill discovery or the native turn id.
pub fn handle_prompt(state: Arc<BridgeState>, id: RpcId, params: Value) {
    let Some(session_id) = params.get("sessionId").and_then(Value::as_str) else {
        state.client.send_error(
            id,
            RpcError::invalid_params("session/prompt requires sessionId"),
        );
        return;
    };
    let session_id = session_id.to_owned();
    let (tx, rx) = oneshot::channel();
    {
        let mut active = state
            .prompts
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if active.contains_key(&session_id) {
            state.client.send_error(
                id,
                RpcError::invalid_request("A prompt is already active on this session"),
            );
            return;
        }
        active.insert(
            session_id.clone(),
            ActivePrompt {
                request_id: id.clone(),
                session_id: session_id.clone(),
                turn_id: None,
                cancelled: false,
                projection_failed: false,
                last_error: None,
                buffer: PromptOutputBuffer::new(),
                projection: TurnProjectionState::default(),
                completion: Some(tx),
            },
        );
    }
    tokio::spawn(async move {
        let result = run_prompt(&state, &id, &params, &session_id, rx).await;
        let mut active = state
            .prompts
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if active
            .get(&session_id)
            .is_some_and(|entry| entry.request_id == id)
        {
            active.remove(&session_id);
        }
        drop(active);
        crate::reply(&state, id, result);
    });
}

async fn run_prompt(
    state: &Arc<BridgeState>,
    request_id: &RpcId,
    params: &Value,
    session_id: &str,
    rx: oneshot::Receiver<TurnResolution>,
) -> Result<Option<Value>, RpcError> {
    if state.auth.is_warm() {
        return Err(RpcError::auth_required());
    }
    state.open_completion.prompt_starting();
    let blocks = params
        .get("prompt")
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError::invalid_params("session/prompt requires prompt array"))?;

    let (cwd, model, effort, mode, collab_mode, had_title) = {
        state.ensure_session_accessible(session_id)?;
        let sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let s = sessions
            .get(session_id)
            .ok_or_else(|| RpcError::session_not_found(session_id))?;
        (
            s.cwd.clone(),
            s.model.clone(),
            s.effort.clone(),
            s.mode,
            s.collaboration_mode.clone(),
            s.has_title,
        )
    };

    let codex = state.require_codex().await?;
    state.await_pending_persist(session_id).await;
    let prompt_text = plain_prompt_text(blocks);
    let account_type = if prompt_text.trim() == "/logout" {
        state.auth.ensure_account_type(&codex).await
    } else {
        state.auth.account_type().await
    };
    let slash = handle_slash_command(
        &codex,
        &state.client,
        session_id,
        &cwd,
        &model,
        &effort,
        mode.id(),
        account_type.as_deref(),
        &prompt_text,
    )
    .await?;

    let (effective_blocks, review_instructions) = match slash {
        SlashAction::Completed => return Ok(Some(json!({ "stopReason": "end_turn" }))),
        SlashAction::TogglePlan => {
            let mut sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(s) = sessions.get_mut(session_id) {
                s.collaboration_mode = if s.collaboration_mode == "plan" {
                    "default"
                } else {
                    "plan"
                }
                .into();
            }
            return Ok(Some(json!({ "stopReason": "end_turn" })));
        }
        SlashAction::StartGoalTurn(obj) => (vec![json!({ "type": "text", "text": obj })], None),
        SlashAction::StartReview { instructions } => (Vec::new(), Some(instructions)),
        SlashAction::NotACommand => (blocks.clone(), None),
    };

    let dispatch_key = request_id.as_str().map(str::to_owned);
    let mut bound_turn_id: Option<String> = None;
    let turn_result = async {
        let started = if let Some(instructions) = review_instructions {
            let _work = state.open_completion.begin_native_work();
            codex
                .send_request(
                    "review/start",
                    json!({ "threadId": session_id, "instructions": instructions }),
                )
                .await?
        } else {
            // A live skill upgrade can precede its filesystem notification.
            let catalog = fetch_enabled_skills(&codex, &cwd, true).await?;
            let skills = extract_skill_inputs(&prompt_text, &catalog);
            let mut turn_params = json!({
                "threadId": session_id, "input": convert_prompt_blocks(&effective_blocks, skills),
                "cwd": cwd, "approvalPolicy": mode.approval_policy(),
                "sandboxPolicy": mode.sandbox_policy(), "model": model, "effort": effort
            });
            if collab_mode == "plan" {
                turn_params["collaborationMode"] =
                    json!({ "mode": "plan", "settings": { "model": model } });
            }
            start_native_turn(
                state,
                &codex,
                turn_params,
                dispatch_key.as_deref(),
                &collab_mode,
            )
            .await?
        };
        let turn_id = started
            .pointer("/turn/id")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::internal_error("codex turn start missing turn.id"))?
            .to_owned();
        bound_turn_id = Some(turn_id.clone());
        if state
            .prompts
            .bind_turn(&state.client, session_id, &turn_id)
        {
            codex.interrupt_turn(session_id, &turn_id);
        }
        rx.await
            .map_err(|_| RpcError::internal_error("Turn ended without completion"))
    }
    .await;

    let (overflowed, proj_failed, last_error) = {
        let mut active = state
            .prompts
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match active
            .get_mut(session_id)
            .filter(|entry| &entry.request_id == request_id)
        {
            Some(entry) => {
                entry.buffer.close();
                (
                    entry.buffer.has_lost_output(),
                    entry.projection_failed,
                    entry.last_error.take(),
                )
            }
            None => (false, false, None),
        }
    };
    if let Some(tid) = bound_turn_id.as_deref() {
        state.prompts.stop_coordinator.release(session_id, tid);
    }

    match turn_result? {
        TurnResolution::AdministrativeStop(fence) => {
            if !overflowed && !proj_failed {
                let _ = state
                    .client
                    .send_notification("cma/codex/turn-stop-fence", fence);
            }
            Ok(None)
        }
        TurnResolution::Completed(turn) => {
            let status = turn
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            if status == "interrupted" {
                return Ok(Some(json!({ "stopReason": "cancelled" })));
            }
            if status == "failed" {
                let err_msg = turn
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .or(last_error.as_deref())
                    .unwrap_or("Turn failed");
                let tid = turn.get("id").and_then(Value::as_str).unwrap_or("turn");
                if state.client_session_failure.load(Ordering::SeqCst) {
                    return Ok(Some(json!({
                        "stopReason": "end_turn",
                        "_meta": session_failure_meta(tid, err_msg, "provider", "error")
                    })));
                }
                return Err(RpcError::internal_error(err_msg));
            }
            if overflowed {
                return Err(RpcError::internal_error(
                    "Native prompt output buffer overflow",
                ));
            }
            if !had_title {
                maybe_publish_prompt_title(state, session_id, &prompt_text);
            }
            Ok(Some(json!({ "stopReason": "end_turn" })))
        }
    }
}

async fn start_native_turn(
    state: &Arc<BridgeState>,
    codex: &CodexProc,
    turn_params: Value,
    dispatch_key: Option<&str>,
    collab_mode: &str,
) -> Result<Value, RpcError> {
    let coordinator = &state.prompts.stop_coordinator;
    let thread_id = turn_params
        .get("threadId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if coordinator.stop_enabled() {
        if let Some(key) = dispatch_key.filter(|k| is_valid_dispatch_key(k)) {
            if let Some(cap) = codex.stop_capability(&thread_id).await {
                let seq = coordinator.next_sequence()?;
                let _work = state.open_completion.begin_native_work();
                let resp = codex
                    .send_request(
                        "turn/startBound",
                        json!({
                            "turn": turn_params, "listenerIncarnation": cap.listener_incarnation,
                            "dispatchSequence": seq, "dispatchKey": key
                        }),
                    )
                    .await?;
                if cap.seal_version == Some(1) && collab_mode != "plan" {
                    if let Some(tid) = resp.pointer("/turn/id").and_then(Value::as_str) {
                        coordinator.bind(BoundTarget {
                            thread_id,
                            turn_id: tid.to_owned(),
                            listener_incarnation: cap.listener_incarnation,
                            dispatch_sequence: seq,
                            dispatch_key: key.to_owned(),
                        });
                    }
                }
                return Ok(resp);
            }
        }
    }
    let _work = state.open_completion.begin_native_work();
    codex.send_request("turn/start", turn_params).await
}
