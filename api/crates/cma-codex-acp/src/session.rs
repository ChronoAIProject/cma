use cma_codex_acp::{
    first_exact_name, initialize_admitted, live_provider_request, notification_effect,
    release_close_fence, reserve_open_slot, same_session_instance, session_access, session_closing,
    session_config, session_config_fields, session_failure_capability, session_lookup,
    session_model_source, session_probe, session_refresh, session_start, session_target_fields,
    validated_session_effort, NotificationEffect, NotificationFields, ProviderRequest,
    ReleasedCloseFence, SessionAccess, SessionConfig, SessionLookup, SessionModelSource,
    SessionParameterRefusal, SessionRefresh, SessionStart,
};
#[path = "session_lifecycle.rs"]
mod lifecycle;
#[path = "session_open.rs"]
mod open;

use lifecycle::InitState;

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

type CodexStartup = tokio::task::JoinHandle<Result<Arc<CodexProc>, RpcError>>;

pub struct BridgeState {
    pub client: RpcPeer,
    pub initialized: AtomicBool,
    pub client_session_failure: AtomicBool,
    pub codex: AsyncMutex<Option<Arc<CodexProc>>>,
    pub codex_factory: AsyncMutex<Option<CodexFactory>>,
    pub eager_codex: StdMutex<Option<CodexStartup>>,
    init_state: watch::Sender<InitState>,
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
            eager_codex: StdMutex::new(None),
            init_state: watch::channel(InitState::Idle).0,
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

    pub fn is_codex_alive(&self) -> bool {
        self.codex_alive.load(Ordering::SeqCst)
    }

    // formal: core — Read the map entries and apply the observed session probe projection. | session_rules::session_probe
    pub fn probe_session(&self, session_id: &str) -> SessionProbe {
        let generation = self
            .session_generations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .copied();
        let closing = self.is_session_closing(session_id);
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let fields = session_probe(
            sessions
                .get(session_id)
                .map(|entry| (entry.cwd.as_str(), entry.instance_id)),
            generation,
            closing,
        );
        SessionProbe {
            exists: fields.exists,
            closing: fields.closing,
            cwd: fields.cwd.map(str::to_owned),
            generation: fields.generation,
            instance_id: fields.instance,
        }
    }

    // formal: core — Observe instruction refresh before reading the session and apply the exact admission result. | session_rules::session_access
    pub fn ensure_session_accessible(&self, session_id: &str) -> Result<(), RpcError> {
        let refreshing = self
            .refreshing_instructions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(session_id);
        if session_access(refreshing, None) == SessionAccess::Refreshing {
            return Err(RpcError::invalid_request(
                "Agent instructions are being refreshed",
            ));
        }

        let exists = self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(session_id);
        if session_access(refreshing, Some(exists)) == SessionAccess::Missing {
            return Err(RpcError::session_not_found(session_id));
        }
        Ok(())
    }

    // formal: core — Read the close fence and project its held state through the checked count rule. | session_rules::session_closing
    pub fn is_session_closing(&self, session_id: &str) -> bool {
        session_closing(
            self.closing_fences
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(session_id)
                .copied(),
        )
    }

    pub fn begin_close_fence(&self, session_id: &str) {
        let mut fences = self
            .closing_fences
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let count = fences.entry(session_id.to_owned()).or_insert(0);
        // Keep the native overflow behavior when the counter is exhausted.
        *count = reserve_open_slot(*count, usize::MAX).unwrap_or_else(|| *count + 1);
    }

    // formal: core — Read the current close fence and apply the checked release disposition under the map lock. | session_rules::release_close_fence
    pub fn end_close_fence(&self, session_id: &str) {
        let mut fences = self
            .closing_fences
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match release_close_fence(fences.get(session_id).copied()) {
            ReleasedCloseFence::Missing => {}
            ReleasedCloseFence::Remove => {
                fences.remove(session_id);
            }
            ReleasedCloseFence::Keep(remaining) => {
                if let Some(count) = fences.get_mut(session_id) {
                    *count = remaining;
                }
            }
        }
    }

    // formal: core — Apply the checked refresh disposition under the session lock. | session_notification::session_refresh
    pub fn mark_refreshing(&self, session_id: &str, active: bool) {
        let mut set = self
            .refreshing_instructions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match session_refresh(session_id, active) {
            SessionRefresh::Mark(id) => {
                set.insert(id.to_owned());
            }
            SessionRefresh::Clear(id) => {
                set.remove(id);
            }
        }
    }

    pub fn on_codex_notification(self: &Arc<Self>, notif: CodexNotification) {
        let effect = notification_effect(NotificationFields {
            method: &notif.method,
            thread: notif.params.get("threadId").and_then(Value::as_str),
            thread_name: notif.params.get("threadName").and_then(Value::as_str),
            cwd: notif
                .params
                .pointer("/threadSettings/cwd")
                .and_then(Value::as_str),
        });
        let removed = match &effect {
            NotificationEffect::Retire(thread) => {
                self.open_completion.retire(thread);
                false
            }
            NotificationEffect::LoginCompleted => {
                let auth = Arc::clone(&self.auth);
                let params = notif.params.clone();
                tokio::spawn(async move { auth.on_login_completed(&params).await });
                false
            }
            NotificationEffect::AccountUpdated => {
                let auth = Arc::clone(&self.auth);
                let account = notif.params.get("account").cloned();
                tokio::spawn(async move {
                    auth.set_account(account.filter(|v| !v.is_null())).await;
                });
                false
            }
            NotificationEffect::RefreshSkills => {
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
                                move || {
                                    same_session_instance(
                                        inst,
                                        st.probe_session(&sid_probe).instance_id,
                                    )
                                },
                            )
                            .await;
                        }
                    }
                });
                false
            }
            NotificationEffect::DropPlaceholderIfPending(thread) => self
                .suppress_placeholder_name
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(*thread),
            NotificationEffect::UpdateWorkspace { thread, cwd } => {
                let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(session) = sessions.get_mut(*thread) {
                    session.cwd = (*cwd).to_owned();
                }
                false
            }
            NotificationEffect::Forward => false,
        };
        if cma_codex_acp::notification_consumed(&effect, removed) {
            return;
        }
        self.prompts.on_codex_notification(&self.client, notif);
    }

    pub fn on_codex_server_request(self: &Arc<Self>, req: CodexServerRequest) {
        let state = Arc::clone(self);
        tokio::spawn(async move {
            let Some((codex, intent)) =
                live_provider_request(state.require_codex().await.ok(), &req.method)
            else {
                return;
            };
            match intent {
                ProviderRequest::Refresh => {
                    match state
                        .auth
                        .handle_token_refresh(&state.client, &req.params)
                        .await
                    {
                        Ok(tokens) => codex.send_response(req.id, tokens),
                        Err(err) => codex.send_error(req.id, err),
                    }
                }
                ProviderRequest::Approval(method) => {
                    match handle_approval_request(&state.client, method, &req.params).await {
                        Ok(res) => codex.send_response(req.id, res),
                        Err(err) => codex.send_error(req.id, err),
                    }
                }
                ProviderRequest::Unknown(method) => {
                    codex.send_error(req.id, RpcError::method_not_found(method));
                }
            }
        });
    }

    pub fn on_codex_exit(&self) {
        self.codex_alive.store(false, Ordering::SeqCst);
        self.open_completion.retire_all();
        self.prompts.fail_all("codex app-server exited");
    }

    pub async fn handle_initialize(self: &Arc<Self>, params: &Value) -> Result<Value, RpcError> {
        if !initialize_admitted(self.initialized.swap(true, Ordering::SeqCst)) {
            return Err(RpcError::already_initialized());
        }
        self.mark_initialize_queued();
        let supports_failure = params
            .pointer("/clientCapabilities/_meta/jetbrains/air/capabilities")
            .and_then(Value::as_array)
            .is_some_and(|values| {
                let capabilities: Vec<_> = values.iter().map(Value::as_str).collect();
                session_failure_capability(&capabilities)
            });
        self.client_session_failure
            .store(supports_failure, Ordering::SeqCst);

        let codex = match session_start(self.ensure_codex_initialized().await) {
            SessionStart::Ready(codex) => codex,
            SessionStart::Refuse {
                error,
                reset_initialization,
            } => {
                if reset_initialization {
                    self.initialized.store(false, Ordering::SeqCst);
                }
                self.finish_initialize(Err(()));
                return Err(error);
            }
        };
        self.finish_initialize(Ok(codex));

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
        let (session_id, model_id) = session_target_fields(
            params.get("sessionId").and_then(Value::as_str),
            params.get("modelId").and_then(Value::as_str),
        )
        .map_err(|error| {
            RpcError::invalid_params(match error {
                SessionParameterRefusal::Session => "session/set_model requires sessionId",
                SessionParameterRefusal::Selection | SessionParameterRefusal::Value => {
                    "session/set_model requires modelId"
                }
            })
        })?;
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
        let session = match session_lookup(session_id, sessions.get_mut(session_id)) {
            SessionLookup::Found(session) => session,
            SessionLookup::Missing(id) => return Err(RpcError::session_not_found(id)),
        };
        session.model = model;
        session.effort = effort;
        session.models_cache = models;
        Ok(json!({}))
    }

    pub async fn handle_set_config_option(&self, params: &Value) -> Result<Value, RpcError> {
        let (session_id, config_id, value) = session_config_fields(
            params.get("sessionId").and_then(Value::as_str),
            params.get("configId").and_then(Value::as_str),
            params.get("value").and_then(Value::as_str),
        )
        .map_err(|error| {
            RpcError::invalid_params(match error {
                SessionParameterRefusal::Session => "Missing sessionId",
                SessionParameterRefusal::Selection => "Missing configId",
                SessionParameterRefusal::Value => "Missing value",
            })
        })?;
        self.ensure_session_accessible(session_id)?;
        let codex = self.require_codex().await?;
        match session_config(config_id) {
            SessionConfig::ReasoningEffort => {
                let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let session = match session_lookup(session_id, sessions.get_mut(session_id)) {
                    SessionLookup::Found(session) => session,
                    SessionLookup::Missing(id) => return Err(RpcError::session_not_found(id)),
                };
                let model_ids: Vec<_> = session
                    .models_cache
                    .iter()
                    .map(|model| model.id.as_str())
                    .collect();
                let efforts = first_exact_name(&model_ids, &session.model).map(|index| {
                    session.models_cache[index]
                        .supported_reasoning_efforts
                        .iter()
                        .map(|option| option.reasoning_effort.as_str())
                        .collect::<Vec<_>>()
                });
                let Some(effort) = validated_session_effort(efforts.as_deref(), value) else {
                    return Err(RpcError::invalid_params(format!(
                        "Unsupported reasoning effort: {value}"
                    )));
                };
                session.effort = effort.to_owned();
                Ok(
                    json!({ "configOptions": build_config_options(&session.models_cache, &session.model, &session.effort) }),
                )
            }
            SessionConfig::Model => {
                let mut models = fetch_available_models(&codex).await?;
                let model_ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
                if let SessionModelSource::FetchManaged { model } =
                    session_model_source(&model_ids, value)
                {
                    if let Some(m) = fetch_managed_model(&codex, model).await {
                        models.push(m);
                    } else {
                        return Err(RpcError::internal_error(format!("Unknown model {model}")));
                    }
                }
                let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let session = match session_lookup(session_id, sessions.get_mut(session_id)) {
                    SessionLookup::Found(session) => session,
                    SessionLookup::Missing(id) => return Err(RpcError::session_not_found(id)),
                };
                session.model = value.to_owned();
                session.models_cache = models;
                Ok(
                    json!({ "configOptions": build_config_options(&session.models_cache, &session.model, &session.effort) }),
                )
            }
            SessionConfig::Unknown(other) => Err(RpcError::invalid_params(format!(
                "Unknown configId: {other}"
            ))),
        }
    }

    pub async fn handle_set_mode(&self, params: &Value) -> Result<Value, RpcError> {
        let (session_id, mode_id) = session_target_fields(
            params.get("sessionId").and_then(Value::as_str),
            params.get("modeId").and_then(Value::as_str),
        )
        .map_err(|error| {
            RpcError::invalid_params(match error {
                SessionParameterRefusal::Session => "session/set_mode requires sessionId",
                SessionParameterRefusal::Selection | SessionParameterRefusal::Value => {
                    "session/set_mode requires modeId"
                }
            })
        })?;
        self.ensure_session_accessible(session_id)?;
        let preset = ModePreset::from_id(mode_id)
            .ok_or_else(|| RpcError::invalid_params(format!("Unknown modeId: {mode_id}")))?;
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = match session_lookup(session_id, sessions.get_mut(session_id)) {
                SessionLookup::Found(session) => session,
                SessionLookup::Missing(id) => return Err(RpcError::session_not_found(id)),
            };
            session.mode = preset;
        }
        emit_current_mode_update(&self.client, session_id, preset);
        Ok(json!({}))
    }
}
