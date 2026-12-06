//! Correlated ACP observations; requested identity alone is never native proof.
use layer3_adapter::agent_capacity_recovery::ConfirmedAgentState;
use layer3_adapter::wire::v4::OpenAgentSignInNotice;
use layer3_adapter::{ConversationId, PromptIdentity, PromptResponse, RequestPermissionRequest};
use serde_json::{json, Value};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tokio::sync::oneshot;

use crate::bridge::{Bridge, StartupConversation};

struct StartupCall {
    id: &'static str,
    reply: oneshot::Sender<Value>,
}

#[derive(Default)]
pub(in crate::bridge) struct Startup {
    started: AtomicBool,
    #[cfg(target_os = "linux")]
    persist_deferred: AtomicBool,
    pending: Mutex<Option<StartupCall>>,
    sign_in: Mutex<Option<OpenAgentSignInNotice>>,
}

impl Startup {
    pub(in crate::bridge) fn observe_sign_in(&self, frame: &[u8]) -> Option<Vec<u8>> {
        let pending = self.pending.lock().expect("startup state lock poisoned");
        pending.as_ref()?;
        drop(pending);
        let frame: Value = serde_json::from_slice(frame).ok()?;
        if frame.get("method").and_then(Value::as_str) != Some("elicitation/create") {
            return None;
        }
        let id = frame.get("id")?;
        let text = |name: &str| frame.get("params")?.get(name)?.as_str();
        let url = text("url").filter(|url| url.starts_with("https://"));
        let code = text("userCode").or_else(|| text("code"));
        let message = text("message");
        let valid = |text: &str, limit: usize| {
            text.len() <= limit
                && !text
                    .chars()
                    .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
        };
        let notice = url
            .filter(|url| {
                valid(url, 4096)
                    && code.is_none_or(|code| valid(code, 512))
                    && message.is_none_or(|message| valid(message, 4096))
            })
            .map(|url| OpenAgentSignInNotice {
                url: url.to_owned(),
                code: code.map(str::to_owned),
                message: message.map(str::to_owned),
            });
        let action = if let Some(notice) = notice {
            *self.sign_in.lock().expect("startup notice lock poisoned") = Some(notice);
            "accept"
        } else {
            "decline"
        };
        // Accept the browser challenge; the provider still controls completion.
        serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": id, "result": {"action": action}})).ok()
    }

    pub(in crate::bridge) fn take_reply(
        &self,
        frame: &[u8],
    ) -> Option<(oneshot::Sender<Value>, Value)> {
        let mut pending = self.pending.lock().expect("startup state lock poisoned");
        let id = pending.as_ref()?.id;
        let value: Value = serde_json::from_slice(frame).ok()?;
        if value.get("method").is_some() || value.get("id").and_then(Value::as_str) != Some(id) {
            return None;
        }
        Some((pending.take()?.reply, value))
    }
}

impl Bridge {
    pub(crate) fn startup_sign_in_notice(&self) -> Option<OpenAgentSignInNotice> {
        self.startup
            .sign_in
            .lock()
            .expect("startup notice lock poisoned")
            .clone()
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn persist_deferred(&self) -> bool {
        self.startup.persist_deferred.load(Ordering::Acquire)
    }

    /// Verify one native conversation before publishing; on failure/cancel,
    /// the slot owner cleans up and checks the durable record before relaunch.
    pub(crate) async fn verify_startup(
        &self,
        cwd: &str,
        conversation: StartupConversation<'_>,
        deadline: tokio::time::Instant,
    ) -> io::Result<ConversationId> {
        if self.startup.started.swap(true, Ordering::AcqRel) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "native conversation startup has already been issued",
            ));
        }
        let verify = async {
            let init = json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "elicitation": {"url": {}}, "_meta": {"jetbrains": {"air": {"version": 1, "capabilities": ["sessionFailure"]}}}}});
            let initialized = self
                .startup_call(deadline, "cma-runtime-initialize", "initialize", init)
                .await?;
            if initialized.get("protocolVersion").and_then(Value::as_u64) != Some(1) {
                return Err(invalid("native initialization returned another protocol"));
            }
            let servers: Vec<_> = crate::link::startup_access_tool().into_iter().collect();
            let mut params = json!({ "cwd": cwd, "mcpServers": servers });
            let (method, expected) = match conversation {
                StartupConversation::New => ("session/new", None),
                StartupConversation::Load(id) if valid_conversation_id(&id.0) => {
                    if initialized.pointer("/agentCapabilities/loadSession")
                        != Some(&Value::Bool(true))
                    {
                        return Err(invalid(
                            "native agent does not support loading a conversation",
                        ));
                    }
                    params["sessionId"] = json!(id);
                    ("session/load", Some(id))
                }
                StartupConversation::Load(_) => {
                    return Err(invalid("native conversation ID is invalid"));
                }
            };
            let result = self
                .startup_call(deadline, "cma-runtime-session", method, params)
                .await?;
            match (expected, result.get("sessionId")) {
                (Some(id), None) => Ok(id.clone()),
                (Some(id), Some(value)) if value.as_str() == Some(id.0.as_ref()) => Ok(id.clone()),
                (None, Some(Value::String(id))) if valid_conversation_id(id) => {
                    #[cfg(target_os = "linux")]
                    if result.pointer("/_meta/cma/persistDeferred") == Some(&Value::Bool(true)) {
                        self.startup.persist_deferred.store(true, Ordering::Release);
                    }
                    Ok(ConversationId::new(id.as_str()))
                }
                _ => Err(invalid(
                    "native startup returned a different or missing conversation",
                )),
            }
        };
        let verified = tokio::select! {
            biased;
            _ = self.ended() => Err(io::Error::new(io::ErrorKind::BrokenPipe, "native process exited during startup")),
            result = tokio::time::timeout_at(deadline, verify) => {
                result.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "native conversation startup timed out"))?
            }
        }?;
        self.retained_output.bind_conversation(verified.clone());
        Ok(verified)
    }

    async fn startup_call(
        &self,
        deadline: tokio::time::Instant,
        id: &'static str,
        method: &str,
        params: Value,
    ) -> io::Result<Value> {
        if tokio::time::Instant::now() >= deadline {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        let (reply, receiver) = oneshot::channel();
        let frame = serde_json::to_vec(
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        )?;
        {
            let mut pending = self
                .startup
                .pending
                .lock()
                .expect("startup state lock poisoned");
            pending.replace(StartupCall { id, reply });
        }
        let pipe = |msg| io::Error::new(io::ErrorKind::BrokenPipe, msg);
        if !self.send_input(frame, None).await {
            return Err(pipe("native startup input was closed"));
        }
        let mut response = receiver
            .await
            .map_err(|_| pipe("native startup reply was lost"))?;
        if response.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || response.get("error").is_some()
        {
            return Err(invalid("native startup was refused"));
        }
        let result = response["result"].take();
        if !result.is_object() {
            return Err(invalid("native startup returned no result"));
        }
        Ok(result)
    }
}

fn invalid(detail: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail)
}

#[derive(Default)]
pub(in crate::bridge) struct NativeObservation {
    pub revision: u64,
    pub pending_output: bool,
    pub conversation_id: Option<String>,
    pub native_state: Option<ConfirmedAgentState>,
    pending_open: Option<(Value, Option<String>)>,
    pending_close: Option<Value>,
    uncertain: bool,
    approval: Option<(Value, Vec<String>)>,
}

impl NativeObservation {
    pub fn invalidate(&mut self) {
        tracing::debug!("native conversation observation is unconfirmed");
        self.uncertain = true;
        self.clear();
    }

    fn clear(&mut self) {
        self.conversation_id = None;
        self.native_state = None;
        self.pending_open = None;
        self.pending_close = None;
        self.approval = None;
    }

    pub fn input(&mut self, frame: &[u8]) {
        self.revision = self.revision.saturating_add(1);
        let Ok(value) = serde_json::from_slice::<Value>(frame) else {
            self.invalidate();
            return;
        };
        match value.get("method").and_then(Value::as_str) {
            Some("session/load" | "session/new") => {
                // Loading does not prove that an existing or uncertain prompt
                // stopped. Once correlation is lost, a later load cannot erase it.
                if self.uncertain
                    || self.pending_open.is_some()
                    || self.pending_close.is_some()
                    || matches!(
                        self.native_state,
                        Some(
                            ConfirmedAgentState::Working { .. }
                                | ConfirmedAgentState::WaitingApproval { .. }
                        )
                    )
                {
                    self.invalidate();
                    return;
                }
                self.clear();
                let Some(id) = value.get("id").filter(|id| valid_call(id)) else {
                    self.invalidate();
                    return;
                };
                let session = if value["method"] == "session/load" {
                    let Some(session) = session(&value) else {
                        self.invalidate();
                        return;
                    };
                    Some(session.to_owned())
                } else {
                    None
                };
                self.pending_open = Some((id.clone(), session));
            }
            Some("session/prompt") => {
                let prompt = value
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(PromptIdentity::parse);
                // Overlapping or foreign prompts make the native state uncertain.
                if session(&value) != self.conversation_id.as_deref()
                    || self.conversation_id.is_none()
                    || self.native_state != Some(ConfirmedAgentState::Idle)
                {
                    self.invalidate();
                    return;
                }
                if let Some(prompt) = prompt {
                    self.native_state = Some(ConfirmedAgentState::Working {
                        prompt_id: prompt.as_str().into(),
                    });
                } else {
                    self.invalidate();
                }
            }
            Some("session/close") => {
                if !self.uncertain
                    && self.pending_open.is_none()
                    && self.pending_close.is_none()
                    && self.native_state == Some(ConfirmedAgentState::Idle)
                    && session(&value) == self.conversation_id.as_deref()
                {
                    if let Some(id) = value.get("id").filter(|id| valid_call(id)) {
                        self.clear();
                        self.pending_close = Some(id.clone());
                        return;
                    }
                }
                self.invalidate();
            }
            Some("session/cancel") => self.invalidate(),
            None => self.answer_permission(&value),
            _ => {}
        }
    }

    pub fn output(&mut self, frame: &[u8]) {
        self.revision = self.revision.saturating_add(1);
        let Ok(value) = serde_json::from_slice::<Value>(frame) else {
            self.invalidate();
            return;
        };
        if value.get("method").is_some() {
            if value["method"] == "session/request_permission" {
                self.permission(&value);
            }
            return;
        }
        if self
            .pending_open
            .as_ref()
            .is_some_and(|(id, _)| value.get("id") == Some(id))
        {
            let (_, requested) = self.pending_open.take().expect("correlated open");
            let result = value.get("result").filter(|result| result.is_object());
            if value.get("error").is_some()
                || result.is_none()
                || value
                    .pointer("/result/sessionId")
                    .is_some_and(|id| !id.is_string())
            {
                self.invalidate();
                return;
            }
            let returned = value.pointer("/result/sessionId").and_then(Value::as_str);
            let confirmed = match (requested, returned) {
                (Some(requested), None) => Some(requested),
                (Some(requested), Some(returned)) if requested == returned => Some(requested),
                (None, Some(returned)) if !returned.is_empty() => Some(returned.to_owned()),
                _ => None,
            };
            if let Some(confirmed) = confirmed {
                self.native_state = Some(ConfirmedAgentState::Idle);
                self.conversation_id = Some(confirmed);
            } else {
                self.invalidate();
            }
            return;
        }
        if self
            .pending_close
            .as_ref()
            .is_some_and(|id| value.get("id") == Some(id))
        {
            self.pending_close = None;
            if value.get("error").is_some()
                || value.get("result").is_none_or(|result| !result.is_object())
            {
                self.invalidate();
            }
            return;
        }
        let prompt = match &self.native_state {
            Some(
                ConfirmedAgentState::Working { prompt_id }
                | ConfirmedAgentState::WaitingApproval { prompt_id, .. },
            ) => prompt_id,
            _ => return,
        };
        if value.get("id").and_then(Value::as_str) != Some(prompt.as_str()) {
            return;
        }
        // Errors and malformed terminal results cannot establish native idleness.
        let terminal = value.get("error").is_none()
            && value.get("result").is_some_and(|result| {
                serde_json::from_value::<PromptResponse>(result.clone()).is_ok()
            });
        if terminal {
            self.native_state = Some(ConfirmedAgentState::Idle);
            self.approval = None;
        } else {
            self.invalidate();
        }
    }

    fn permission(&mut self, value: &Value) {
        let parsed = value
            .get("params")
            .cloned()
            .and_then(|params| serde_json::from_value::<RequestPermissionRequest>(params).ok());
        let Some(request) = parsed else {
            self.invalidate();
            return;
        };
        let Some(call) = value.get("id").filter(|id| valid_call(id)) else {
            self.invalidate();
            return;
        };
        if self.conversation_id.as_deref() != Some(request.session_id.0.as_ref()) {
            self.invalidate();
            return;
        }
        let Some(approval_id) = layer3_adapter::hosted::observed_permission_id(&request, call)
        else {
            self.invalidate();
            return;
        };
        let prompt_id = match &self.native_state {
            Some(ConfirmedAgentState::Working { prompt_id }) => prompt_id.clone(),
            Some(ConfirmedAgentState::WaitingApproval {
                prompt_id,
                approval_id: current,
            }) if current == &approval_id => prompt_id.clone(),
            _ => {
                self.invalidate();
                return;
            }
        };
        self.approval = Some((
            call.clone(),
            request
                .options
                .iter()
                .map(|option| option.option_id.0.to_string())
                .collect(),
        ));
        self.native_state = Some(ConfirmedAgentState::WaitingApproval {
            prompt_id,
            approval_id,
        });
    }

    fn answer_permission(&mut self, value: &Value) {
        let Some((call, options)) = &self.approval else {
            return;
        };
        if value.get("id") != Some(call) {
            return;
        }
        let valid = value.get("error").is_none()
            && match value
                .pointer("/result/outcome/outcome")
                .and_then(Value::as_str)
            {
                Some("cancelled") => true,
                Some("selected") => value
                    .pointer("/result/outcome/optionId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| options.iter().any(|option| option == id)),
                _ => false,
            };
        self.native_state = match self.native_state.take() {
            Some(ConfirmedAgentState::WaitingApproval { prompt_id, .. }) if valid => {
                Some(ConfirmedAgentState::Working { prompt_id })
            }
            _ => None,
        };
        self.approval = None;
        if self.native_state.is_none() {
            self.invalidate();
        }
    }
}

fn valid_call(value: &Value) -> bool {
    matches!(value, Value::String(_) | Value::Number(_))
}

fn session(value: &Value) -> Option<&str> {
    value
        .pointer("/params/sessionId")
        .and_then(Value::as_str)
        .filter(|id| valid_conversation_id(id))
}

fn valid_conversation_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 1_024 && !id.chars().any(char::is_control)
}

#[cfg(test)]
#[path = "bridge_native_state_tests.rs"]
mod tests;
