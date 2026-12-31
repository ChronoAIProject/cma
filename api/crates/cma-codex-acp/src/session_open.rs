use std::sync::atomic::Ordering;
use std::sync::Arc;

use cma_codex_acp::{
    configured_provider, has_session_title, needs_history_read, plan_session_load,
    select_opened_thread,
};
use serde_json::{json, Value};

use crate::commands::publish_available_commands;
use crate::instructions::read_agents_md_hash;
use crate::jsonrpc::RpcError;
use crate::mcp::build_session_config;
use crate::models::{
    apply_configured_managed_model, build_config_options, build_models_state, fetch_model_list,
    ModelInfo,
};
use crate::open_completion::{OpenKind, EVIDENCE_TIMEOUT};
use crate::permissions::{default_mode_from_thread, modes_state, ModePreset};
use crate::projection::{history_title_update, project_history_turns, runtime_metadata_update};
use crate::session::{BridgeState, SessionEntry};

impl BridgeState {
    pub async fn handle_session_new(self: &Arc<Self>, params: &Value) -> Result<Value, RpcError> {
        let _exclusive = self
            .open_completion
            .exclusive(None, |sid| self.probe_session(sid))
            .await?;
        self.open_completion.begin_open(
            OpenKind::New,
            params,
            |sid| self.probe_session(sid),
            self.is_codex_alive(),
        );
        let outcome = self.session_new_inner(params).await;
        if outcome.is_err() {
            self.open_completion.clear_opening();
        }
        outcome
    }

    async fn session_new_inner(self: &Arc<Self>, params: &Value) -> Result<Value, RpcError> {
        let codex = self.require_codex().await?;
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("session/new requires cwd"))?;
        let mcp_servers = params
            .get("mcpServers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let additional_dirs = params.get("additionalDirectories").cloned();
        let has_additional_dirs = additional_dirs
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        let config = build_session_config(additional_dirs.as_ref(), &mcp_servers)?;
        let defer_persist = self.defer_empty_persist;
        let check =
            self.open_completion
                .prepare_native_open(OpenKind::New, None, self.is_codex_alive());

        let open_fut = async {
            let mut start_params = json!({
                "cwd": cwd,
                "config": config,
                "persistExtendedHistory": true,
                "experimentalRawEvents": false
            });
            if let Ok(provider) = std::env::var("CODEX_MODEL_PROVIDER") {
                if !provider.is_empty() {
                    start_params["modelProvider"] = Value::String(provider);
                }
            }
            let resp = codex.send_request("thread/start", start_params).await?;
            let thread_id = resp
                .pointer("/thread/id")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::internal_error("thread/start missing thread.id"))?
                .to_owned();
            self.open_completion.record_native_open_result(
                Some(&thread_id),
                resp.get("cwd").and_then(Value::as_str),
            );
            // Persist untouched conversations before Ready, or defer off session/new.
            if defer_persist {
                self.spawn_deferred_empty_persist(Arc::clone(&codex), thread_id);
            } else {
                codex
                    .send_request(
                        "thread/name/set",
                        json!({ "threadId": thread_id, "name": "New Agent" }),
                    )
                    .await?;
            }
            Ok::<Value, RpcError>(resp)
        };
        let cfg_fut = async {
            tokio::time::timeout(
                EVIDENCE_TIMEOUT,
                codex.send_request("config/read", json!({ "includeLayers": false })),
            )
            .await
            .ok()
            .and_then(Result::ok)
        };
        let (open_res, models_res, cfg_read) =
            tokio::join!(open_fut, fetch_model_list(&codex), cfg_fut);
        if let Some((_, binding, _)) = check {
            self.open_completion
                .apply_new_eligibility(&binding, cwd, &config, cfg_read.as_ref());
        }
        let resp = open_res?;
        let mut models = models_res?;
        apply_configured_managed_model(&mut models, cfg_read.as_ref());

        let session_id = resp
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .unwrap()
            .to_owned();
        let actual_cwd = resp
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or(cwd)
            .to_owned();
        let (model, effort, mode) = extract_thread_settings(&resp, &models);
        let inst = self.install_session(
            &session_id,
            SessionEntry {
                instance_id: 0,
                cwd: actual_cwd.clone(),
                additional_directories: additional_dirs,
                model: model.clone(),
                effort: effort.clone(),
                mode,
                collaboration_mode: "default".into(),
                instruction_mcp_servers: Some(mcp_servers),
                instruction_hash: read_agents_md_hash(),
                has_title: false,
                models_cache: models.clone(),
            },
        );
        self.emit_open_metadata(&session_id, &actual_cwd, resp.get("thread"));
        self.open_completion.finish_open(
            &session_id,
            |sid| self.probe_session(sid),
            self.is_codex_alive(),
        );
        self.schedule_deferred_metadata(session_id.clone(), actual_cwd, inst, has_additional_dirs);

        let mut out = json!({
            "sessionId": session_id,
            "modes": modes_state(mode),
            "models": build_models_state(&models, &model, &effort),
            "configOptions": build_config_options(&models, &model, &effort)
        });
        if defer_persist {
            out["_meta"] = json!({ "cma": { "persistDeferred": true } });
        }
        Ok(out)
    }

    pub async fn handle_session_load_or_resume(
        self: &Arc<Self>,
        kind: OpenKind,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("session/load requires sessionId"))?
            .to_owned();
        let _exclusive = self
            .open_completion
            .exclusive(Some(&session_id), |sid| self.probe_session(sid))
            .await?;
        self.open_completion.begin_open(
            kind,
            params,
            |sid| self.probe_session(sid),
            self.is_codex_alive(),
        );
        let outcome = self.session_load_inner(kind, &session_id, params).await;
        if outcome.is_err() {
            self.open_completion.clear_opening();
        }
        outcome
    }

    // formal: blocked — JSON and async native calls stay outside Verus. plan_session_load, configured_provider, select_opened_thread, has_session_title and needs_history_read decide the load effects. | history_read_is_only_for_load_without_inline_turns
    async fn session_load_inner(
        self: &Arc<Self>,
        kind: OpenKind,
        session_id: &str,
        params: &Value,
    ) -> Result<Value, RpcError> {
        let codex = self.require_codex().await?;
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("session/load requires cwd"))?;
        let mcp_servers = params
            .get("mcpServers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let additional_dirs = params.get("additionalDirectories").cloned();
        let config = build_session_config(additional_dirs.as_ref(), &mcp_servers)?;
        let plan = plan_session_load(
            kind,
            params
                .pointer("/_meta/cma/startupVerify")
                .and_then(Value::as_bool),
        );

        let open_fut = async {
            self.await_pending_persist(session_id).await;
            let cfg_read = self
                .open_completion
                .verify_native_open(
                    OpenKind::Resume,
                    Some(session_id),
                    cwd,
                    &config,
                    &codex,
                    |sid| self.probe_session(sid),
                    self.is_codex_alive(),
                )
                .await;
            let mut resume_params = json!({
                "threadId": session_id,
                "cwd": cwd,
                "config": config,
                "persistExtendedHistory": true
            });
            let provider = std::env::var("CODEX_MODEL_PROVIDER").ok();
            if let Some(provider) = configured_provider(provider.as_deref()) {
                resume_params["modelProvider"] = Value::String(provider.to_owned());
            }
            let resp = codex.send_request("thread/resume", resume_params).await?;
            self.open_completion.record_native_open_result(
                resp.pointer("/thread/id").and_then(Value::as_str),
                resp.get("cwd").and_then(Value::as_str),
            );
            let has_turns = resp
                .pointer("/thread/turns")
                .and_then(Value::as_array)
                .is_some();
            let history = if needs_history_read(kind, has_turns) {
                codex
                    .send_request(
                        "thread/read",
                        json!({ "threadId": session_id, "includeTurns": true }),
                    )
                    .await
                    .ok()
            } else {
                None
            };
            Ok::<(Value, Option<Value>, Option<Value>), RpcError>((resp, history, cfg_read))
        };
        let (resp, history_resp, cfg_read, mut models) = if !plan.fetch_models {
            let (resp, history_resp, cfg_read) = open_fut.await?;
            (resp, history_resp, cfg_read, Vec::new())
        } else {
            let (open_res, models_res) = tokio::join!(open_fut, fetch_model_list(&codex));
            let (resp, history_resp, cfg_read) = open_res?;
            (resp, history_resp, cfg_read, models_res?)
        };
        apply_configured_managed_model(&mut models, cfg_read.as_ref());

        let actual_cwd = resp
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or(cwd)
            .to_owned();
        let thread = select_opened_thread(
            history_resp.as_ref().and_then(|h| h.get("thread")),
            resp.get("thread"),
        );
        let has_title =
            has_session_title(thread.and_then(|t| t.get("name")).and_then(Value::as_str));
        let (model, effort, mode) = extract_thread_settings(&resp, &models);
        let inst = self.install_session(
            session_id,
            SessionEntry {
                instance_id: 0,
                cwd: actual_cwd.clone(),
                additional_directories: additional_dirs,
                model: model.clone(),
                effort: effort.clone(),
                mode,
                collaboration_mode: "default".into(),
                instruction_mcp_servers: Some(mcp_servers),
                instruction_hash: read_agents_md_hash(),
                has_title,
                models_cache: models.clone(),
            },
        );
        self.emit_open_metadata(session_id, &actual_cwd, thread);
        if let Some(thread_val) = thread {
            if plan.publish_history {
                for update in project_history_turns(thread_val) {
                    let _ = self.client.send_notification(
                        "session/update",
                        json!({ "sessionId": session_id, "update": update }),
                    );
                }
                if let Some(title_update) = history_title_update(thread_val) {
                    let _ = self.client.send_notification(
                        "session/update",
                        json!({ "sessionId": session_id, "update": title_update }),
                    );
                }
            }
        }
        self.open_completion.finish_open(
            session_id,
            |sid| self.probe_session(sid),
            self.is_codex_alive(),
        );
        if plan.defer_metadata {
            self.schedule_deferred_metadata(session_id.to_owned(), actual_cwd, inst, true);
        }

        Ok(json!({
            "modes": modes_state(mode),
            "models": build_models_state(&models, &model, &effort),
            "configOptions": build_config_options(&models, &model, &effort)
        }))
    }

    fn install_session(&self, session_id: &str, mut entry: SessionEntry) -> u64 {
        let inst = self.next_instance_id.fetch_add(1, Ordering::SeqCst);
        entry.instance_id = inst;
        self.open_completion.installing(session_id, inst);
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.to_owned(), entry);
        inst
    }

    fn emit_open_metadata(&self, session_id: &str, cwd: &str, thread: Option<&Value>) {
        let name = thread
            .and_then(|t| t.get("name"))
            .and_then(Value::as_str)
            .filter(|&n| !n.is_empty() && n != "New Agent");
        let preview = thread
            .and_then(|t| t.get("preview"))
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty());
        let (desc, source) = match (name, preview) {
            (Some(n), _) => (Some(n), Some("provider_title")),
            (None, Some(p)) => (Some(p), Some("prompt_preview")),
            (None, None) => (None, None),
        };
        let update = runtime_metadata_update(None, Some(cwd), desc, source, None, None);
        let _ = self.client.send_notification(
            "session/update",
            json!({ "sessionId": session_id, "update": update }),
        );
    }

    fn schedule_deferred_metadata(
        self: &Arc<Self>,
        session_id: String,
        cwd: String,
        inst: u64,
        force_reload_skills: bool,
    ) {
        let state = Arc::clone(self);
        tokio::spawn(async move {
            tokio::task::yield_now().await;
            let is_current = || state.probe_session(&session_id).instance_id == inst;
            if !is_current() {
                return;
            }
            let Ok(codex) = state.require_codex().await else {
                return;
            };
            let account_type = state.auth.ensure_account_type(&codex).await;
            publish_available_commands(
                &codex,
                &state.client,
                &session_id,
                &cwd,
                account_type.as_deref(),
                force_reload_skills,
                is_current,
            )
            .await;
            if !is_current() {
                return;
            }
            if let Ok(goal_resp) = codex
                .send_request("thread/goal/get", json!({ "threadId": session_id }))
                .await
            {
                if is_current() {
                    let goal = goal_resp.get("goal").cloned().unwrap_or(Value::Null);
                    let _ = state.client.send_notification(
                        "session/update",
                        json!({
                            "sessionId": session_id,
                            "update": { "sessionUpdate": "session_info_update", "_meta": { "goal": goal } }
                        }),
                    );
                }
            }
        });
    }
}

fn extract_thread_settings(resp: &Value, models: &[ModelInfo]) -> (String, String, ModePreset) {
    let model = resp
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| models.iter().find(|m| m.is_default).map(|m| m.id.clone()))
        .or_else(|| models.first().map(|m| m.id.clone()))
        .unwrap_or_else(|| "gpt-6".into());
    let effort = resp
        .get("reasoningEffort")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            models
                .iter()
                .find(|m| m.id == model)
                .map(ModelInfo::default_effort)
        })
        .unwrap_or_else(|| "high".into());
    (model, effort, default_mode_from_thread(resp))
}
