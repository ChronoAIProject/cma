#[path = "session_lifecycle.rs"]
mod lifecycle;
#[path = "session_open.rs"]
mod open;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use serde_json::{json, Value};
use tokio::sync::{watch, Mutex as AsyncMutex};

use crate::auth::{auth_methods, AuthState};
use crate::codex_proc::{
    CodexNotification, CodexProc, CodexServerRequest, ExitHandler, NotificationHandler,
    ServerRequestHandler,
};
use crate::commands::publish_available_commands;
use crate::jsonrpc::{RpcError, RpcPeer};
use crate::models::{
    build_config_options, fetch_available_models, fetch_managed_model, resolve_selected_model,
    ModelInfo,
};
use crate::open_completion::{OpenCompletion, SessionProbe};
use crate::permissions::{emit_current_mode_update, handle_approval_request, ModePreset};
use crate::prompt::{PromptManager, StopCoordinator};

pub type CodexFactory = Box<
    dyn FnOnce(NotificationHandler, ServerRequestHandler, ExitHandler) -> Arc<CodexProc> + Send,
>;

#[derive(Debug, Clone)]
pub struct SessionEntry {
    pub instance_id: u64,
    pub cwd: String,
    pub additional_directories: Option<Value>,
    pub model: String,
    pub effort: String,
    pub mode: ModePreset,
    pub collaboration_mode: String,
    pub instruction_mcp_servers: Option<Vec<Value>>,
    pub instruction_hash: Option<String>,
    pub has_title: bool,
    pub models_cache: Vec<ModelInfo>,
}

pub struct BridgeState {
    pub client: RpcPeer,
    pub initialized: AtomicBool,
    pub client_session_failure: AtomicBool,
    pub codex: AsyncMutex<Option<Arc<CodexProc>>>,
    pub codex_factory: AsyncMutex<Option<CodexFactory>>,
    pub codex_alive: AtomicBool,
    pub sessions: StdMutex<HashMap<String, SessionEntry>>,
    pub session_generations: StdMutex<HashMap<String, u64>>,
    pub closing_fences: StdMutex<HashMap<String, usize>>,
    pub refreshing_instructions: StdMutex<HashSet<String>>,
    pub pending_persists: StdMutex<HashMap<String, watch::Receiver<bool>>>,
    pub suppress_placeholder_name: StdMutex<HashSet<String>>,
    pub defer_empty_persist: bool,
    pub next_instance_id: AtomicU64,
    pub auth: Arc<AuthState>,
    pub open_completion: Arc<OpenCompletion>,
    pub prompts: Arc<PromptManager>,
}

impl BridgeState {
    pub fn new(
        client: RpcPeer,
        stop_coordinator: Arc<StopCoordinator>,
        factory: Option<CodexFactory>,
        defer_empty_persist: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            client,
            initialized: AtomicBool::new(false),
            client_session_failure: AtomicBool::new(false),
            codex: AsyncMutex::new(None),
            codex_factory: AsyncMutex::new(factory),
            codex_alive: AtomicBool::new(false),
            sessions: StdMutex::new(HashMap::new()),
            session_generations: StdMutex::new(HashMap::new()),
            closing_fences: StdMutex::new(HashMap::new()),
            refreshing_instructions: StdMutex::new(HashSet::new()),
            pending_persists: StdMutex::new(HashMap::new()),
            suppress_placeholder_name: StdMutex::new(HashSet::new()),
            defer_empty_persist,
            next_instance_id: AtomicU64::new(1),
            auth: AuthState::new(),
            open_completion: OpenCompletion::new(),
            prompts: PromptManager::new(stop_coordinator),
        })
    }

    pub async fn require_codex(&self) -> Result<Arc<CodexProc>, RpcError> {
        self.codex
            .lock()
            .await
            .clone()
            .ok_or_else(|| RpcError::internal_error("Bridge has not been initialized"))
    }

    pub fn is_codex_alive(&self) -> bool {
        self.codex_alive.load(Ordering::SeqCst)
    }

    pub fn probe_session(&self, session_id: &str) -> SessionProbe {
        let generation = self
            .session_generations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .copied()
            .unwrap_or(0);
        let closing = self.is_session_closing(session_id);
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        match sessions.get(session_id) {
            Some(entry) => SessionProbe {
                exists: true,
                closing,
                cwd: Some(entry.cwd.clone()),
                generation,
                instance_id: entry.instance_id,
            },
            None => SessionProbe {
                exists: false,
                closing,
                cwd: None,
                generation,
                instance_id: 0,
            },
        }
    }

    pub fn ensure_session_accessible(&self, session_id: &str) -> Result<(), RpcError> {
        if self
            .refreshing_instructions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(session_id)
        {
            return Err(RpcError::invalid_request(
                "Agent instructions are being refreshed",
            ));
        }
        if !self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(session_id)
        {
            return Err(RpcError::session_not_found(session_id));
        }
        Ok(())
    }

    pub fn is_session_closing(&self, session_id: &str) -> bool {
        self.closing_fences
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .copied()
            .unwrap_or(0)
            > 0
    }

    pub fn begin_close_fence(&self, session_id: &str) {
        let mut fences = self
            .closing_fences
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *fences.entry(session_id.to_owned()).or_insert(0) += 1;
    }

    pub fn end_close_fence(&self, session_id: &str) {
        let mut fences = self
            .closing_fences
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(count) = fences.get_mut(session_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                fences.remove(session_id);
            }
        }
    }

    pub fn mark_refreshing(&self, session_id: &str, active: bool) {
        let mut set = self
            .refreshing_instructions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if active {
            set.insert(session_id.to_owned());
        } else {
            set.remove(session_id);
        }
    }

    pub fn on_codex_notification(self: &Arc<Self>, notif: CodexNotification) {
        if notif.method == "thread/closed" {
            if let Some(tid) = notif.params.get("threadId").and_then(Value::as_str) {
                self.open_completion.retire(tid);
            }
        }
        if notif.method == "account/login/completed" {
            let auth = Arc::clone(&self.auth);
            let params = notif.params.clone();
            tokio::spawn(async move { auth.on_login_completed(&params).await });
            return;
        }
        if notif.method == "account/updated" {
            let auth = Arc::clone(&self.auth);
            let account = notif.params.get("account").cloned();
            tokio::spawn(async move {
                auth.set_account(account.filter(|v| !v.is_null())).await;
            });
            return;
        }
        if notif.method == "skills/changed" {
            let state = Arc::clone(self);
            tokio::spawn(async move {
                let targets: Vec<(String, String, u64)> = {
                    let sessions = state.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    sessions
                        .iter()
                        .map(|(id, s)| (id.clone(), s.cwd.clone(), s.instance_id))
                        .collect()
                };
                if let Ok(codex) = state.require_codex().await {
                    let account_type = state.auth.ensure_account_type(&codex).await;
                    for (sid, cwd, inst) in targets {
                        let st = Arc::clone(&state);
                        let sid_probe = sid.clone();
                        publish_available_commands(
                            &codex,
                            &state.client,
                            &sid,
                            &cwd,
                            account_type.as_deref(),
                            true,
                            move || st.probe_session(&sid_probe).instance_id == inst,
                        )
                        .await;
                    }
                }
            });
            return;
        }
        if notif.method == "thread/name/updated"
            && notif.params.get("threadName").and_then(Value::as_str) == Some("New Agent")
        {
            if let Some(tid) = notif.params.get("threadId").and_then(Value::as_str) {
                if self
                    .suppress_placeholder_name
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(tid)
                {
                    return;
                }
            }
        }
        if notif.method == "thread/settings/updated" {
            if let (Some(tid), Some(cwd)) = (
                notif.params.get("threadId").and_then(Value::as_str),
                notif
                    .params
                    .pointer("/threadSettings/cwd")
                    .and_then(Value::as_str),
            ) {
                let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = sessions.get_mut(tid) {
                    s.cwd = cwd.to_owned();
                }
            }
        }
        self.prompts.on_codex_notification(&self.client, notif);
    }

    pub fn on_codex_server_request(self: &Arc<Self>, req: CodexServerRequest) {
        let state = Arc::clone(self);
        tokio::spawn(async move {
            let Ok(codex) = state.require_codex().await else {
                return;
            };
            match req.method.as_str() {
                "account/chatgptAuthTokens/refresh" => {
                    match state
                        .auth
                        .handle_token_refresh(&state.client, &req.params)
                        .await
                    {
                        Ok(tokens) => codex.send_response(req.id, tokens),
                        Err(err) => codex.send_error(req.id, err),
                    }
                }
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                    match handle_approval_request(&state.client, &req.method, &req.params).await {
                        Ok(res) => codex.send_response(req.id, res),
                        Err(err) => codex.send_error(req.id, err),
                    }
                }
                _ => codex.send_error(req.id, RpcError::method_not_found(&req.method)),
            }
        });
    }

    pub fn on_codex_exit(&self) {
        self.codex_alive.store(false, Ordering::SeqCst);
        self.open_completion.retire_all();
        self.prompts.fail_all("codex app-server exited");
    }

    pub async fn handle_initialize(self: &Arc<Self>, params: &Value) -> Result<Value, RpcError> {
        if self.initialized.swap(true, Ordering::SeqCst) {
            return Err(RpcError::already_initialized());
        }
        let supports_failure = params
            .pointer("/clientCapabilities/_meta/jetbrains/air/capabilities")
            .and_then(Value::as_array)
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("sessionFailure")));
        self.client_session_failure
            .store(supports_failure, Ordering::SeqCst);

        let st_notif = Arc::clone(self);
        let st_req = Arc::clone(self);
        let st_exit = Arc::clone(self);
        let on_notif: NotificationHandler = Arc::new(move |n| st_notif.on_codex_notification(n));
        let on_req: ServerRequestHandler = Arc::new(move |r| st_req.on_codex_server_request(r));
        let on_exit: ExitHandler = Arc::new(move || st_exit.on_codex_exit());

        let factory = self.codex_factory.lock().await.take();
        let codex = match factory {
            Some(build) => build(on_notif, on_req, on_exit),
            None => match CodexProc::spawn(on_notif, on_req, on_exit) {
                Ok(proc) => proc,
                Err(err) => {
                    self.initialized.store(false, Ordering::SeqCst);
                    return Err(err);
                }
            },
        };
        self.codex_alive.store(codex.is_alive(), Ordering::SeqCst);
        *self.codex.lock().await = Some(Arc::clone(&codex));

        if let Err(err) = codex.initialize().await {
            self.initialized.store(false, Ordering::SeqCst);
            return Err(err);
        }

        Ok(json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "loadSession": true,
                "mcpCapabilities": { "http": true, "sse": false },
                "promptCapabilities": { "image": true, "embeddedContext": true },
                "sessionCapabilities": { "close": {}, "list": {}, "resume": {} }
            },
            "agentInfo": {
                "name": "cma-codex-acp",
                "version": env!("CARGO_PKG_VERSION")
            },
            "authMethods": auth_methods(),
            "_meta": {
                "jetbrains": {
                    "air": { "version": 1, "capabilities": ["sessionFailure"] }
                }
            }
        }))
    }

    pub async fn handle_set_model(&self, params: &Value) -> Result<Value, RpcError> {
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("session/set_model requires sessionId"))?;
        let model_id = params
            .get("modelId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("session/set_model requires modelId"))?;
        let current_effort = {
            self.ensure_session_accessible(session_id)?;
            self.sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(session_id)
                .map(|s| s.effort.clone())
                .ok_or_else(|| RpcError::session_not_found(session_id))?
        };
        let codex = self.require_codex().await?;
        let (model, effort, models) =
            resolve_selected_model(&codex, model_id, &current_effort).await?;
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions
            .get_mut(session_id)
            .ok_or_else(|| RpcError::session_not_found(session_id))?;
        session.model = model;
        session.effort = effort;
        session.models_cache = models;
        Ok(json!({}))
    }

    pub async fn handle_set_config_option(&self, params: &Value) -> Result<Value, RpcError> {
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("Missing sessionId"))?;
        let config_id = params
            .get("configId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("Missing configId"))?;
        let value = params
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("Missing value"))?;
        self.ensure_session_accessible(session_id)?;
        let codex = self.require_codex().await?;
        match config_id {
            "reasoning_effort" => {
                let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let session = sessions
                    .get_mut(session_id)
                    .ok_or_else(|| RpcError::session_not_found(session_id))?;
                let supported = session
                    .models_cache
                    .iter()
                    .find(|m| m.id == session.model)
                    .map(|m| m.supported_reasoning_efforts.is_empty() || m.supports_effort(value))
                    .unwrap_or_else(|| matches!(value, "low" | "medium" | "high" | "xhigh"));
                if !supported {
                    return Err(RpcError::invalid_params(format!(
                        "Unsupported reasoning effort: {value}"
                    )));
                }
                session.effort = value.to_owned();
                Ok(
                    json!({ "configOptions": build_config_options(&session.models_cache, &session.model, &session.effort) }),
                )
            }
            "model" => {
                let mut models = fetch_available_models(&codex).await?;
                if !models.iter().any(|m| m.id == value) {
                    if let Some(m) = fetch_managed_model(&codex, value).await {
                        models.push(m);
                    } else {
                        return Err(RpcError::internal_error(format!("Unknown model {value}")));
                    }
                }
                let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let session = sessions
                    .get_mut(session_id)
                    .ok_or_else(|| RpcError::session_not_found(session_id))?;
                session.model = value.to_owned();
                session.models_cache = models;
                Ok(
                    json!({ "configOptions": build_config_options(&session.models_cache, &session.model, &session.effort) }),
                )
            }
            other => Err(RpcError::invalid_params(format!(
                "Unknown configId: {other}"
            ))),
        }
    }

    pub async fn handle_set_mode(&self, params: &Value) -> Result<Value, RpcError> {
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("session/set_mode requires sessionId"))?;
        let mode_id = params
            .get("modeId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("session/set_mode requires modeId"))?;
        self.ensure_session_accessible(session_id)?;
        let preset = ModePreset::from_id(mode_id)
            .ok_or_else(|| RpcError::invalid_params(format!("Unknown modeId: {mode_id}")))?;
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions
                .get_mut(session_id)
                .ok_or_else(|| RpcError::session_not_found(session_id))?;
            session.mode = preset;
        }
        emit_current_mode_update(&self.client, session_id, preset);
        Ok(json!({}))
    }
}
