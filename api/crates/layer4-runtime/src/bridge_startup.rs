use std::future::Future;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use layer3_adapter::wire::v4::OpenAgentSignInNotice;
use layer3_adapter::ConversationId;
use serde_json::{json, Value};
use tokio::sync::oneshot;

use super::state::valid_conversation_id;
use crate::bridge::{Bridge, StartupConversation};

type StartupReply = (Value, std::time::Instant);

struct StartupCall {
    id: &'static str,
    reply: oneshot::Sender<StartupReply>,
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
    ) -> Option<(oneshot::Sender<StartupReply>, Value)> {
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
    #[cfg(test)]
    pub(crate) async fn verify_startup(
        &self,
        cwd: &str,
        conversation: StartupConversation<'_>,
        deadline: tokio::time::Instant,
    ) -> io::Result<ConversationId> {
        let initialized = self.verify_initialize(deadline).await?;
        self.verify_session(cwd, conversation, &initialized, deadline)
            .await
    }

    pub(crate) async fn verify_initialize(
        &self,
        deadline: tokio::time::Instant,
    ) -> io::Result<Value> {
        if self.startup.started.swap(true, Ordering::AcqRel) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "native conversation startup has already been issued",
            ));
        }
        self.run_startup(deadline, async {
            let init = json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "elicitation": {"url": {}}, "_meta": {"jetbrains": {"air": {"version": 1, "capabilities": ["sessionFailure"]}}}}});
            let initialized = self
                .startup_call(deadline, "cma-runtime-initialize", "initialize", init)
                .await?;
            if initialized.get("protocolVersion").and_then(Value::as_u64) != Some(1) {
                return Err(invalid("native initialization returned another protocol"));
            }
            Ok(initialized)
        })
        .await
    }

    pub(crate) async fn verify_session(
        &self,
        cwd: &str,
        conversation: StartupConversation<'_>,
        initialized: &Value,
        deadline: tokio::time::Instant,
    ) -> io::Result<ConversationId> {
        let verified = self
            .run_startup(deadline, async {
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
                        params["_meta"] = json!({ "cma": { "startupVerify": true } });
                        let method = if initialized
                            .pointer("/agentCapabilities/sessionCapabilities/resume")
                            .is_some_and(|value| !value.is_null() && value.as_bool() != Some(false))
                        {
                            "session/resume"
                        } else {
                            "session/load"
                        };
                        (method, Some(id))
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
                    (Some(id), Some(value)) if value.as_str() == Some(id.0.as_ref()) => {
                        Ok(id.clone())
                    }
                    (None, Some(Value::String(id))) if valid_conversation_id(id) => {
                        #[cfg(target_os = "linux")]
                        if result.pointer("/_meta/cma/persistDeferred") == Some(&Value::Bool(true))
                        {
                            self.startup.persist_deferred.store(true, Ordering::Release);
                        }
                        Ok(ConversationId::new(id.as_str()))
                    }
                    _ => Err(invalid(
                        "native startup returned a different or missing conversation",
                    )),
                }
            })
            .await?;
        self.retained_output.bind_conversation(verified.clone());
        Ok(verified)
    }

    async fn run_startup<T>(
        &self,
        deadline: tokio::time::Instant,
        fut: impl Future<Output = io::Result<T>>,
    ) -> io::Result<T> {
        tokio::select! {
            biased;
            _ = self.ended() => Err(io::Error::new(io::ErrorKind::BrokenPipe, "native process exited during startup")),
            result = tokio::time::timeout_at(deadline, fut) => {
                result.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "native conversation startup timed out"))?
            }
        }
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
        let write_clock = crate::provider_startup_wait::write_clock();
        if !self.send_input(frame, None, write_clock.clone()).await {
            return Err(pipe("native startup input was closed"));
        }
        let (mut response, received) = receiver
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
        if let Some(from) = write_clock.as_ref().and_then(|clock| clock.get()) {
            crate::provider_startup_wait::reply(method, *from, received);
        }
        Ok(result)
    }
}

fn invalid(detail: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail)
}
