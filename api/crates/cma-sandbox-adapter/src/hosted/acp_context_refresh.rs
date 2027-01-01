//! Keep the original idle-session refresh order and its checked custody decisions.
use super::acp_context_refresh_mode::{Mode, RefreshRequest};
use super::context_goal_policy::{
    context_loaded_session_matches, context_refresh_admitted, context_refresh_identity_valid,
    context_remote_probe_allowed,
};
use cma_runtime_wire::agent::{PermissionLevel, ReasoningEffort};
use serde_json::Value;
use std::{future::Future, ops::Deref};

#[derive(serde::Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum ContextRequest<'a> {
    Close {
        session_id: &'a str,
    },
    Load {
        session_id: &'a str,
        cwd: &'a str,
        mcp_servers: &'a serde_json::Value,
    },
}


pub trait RefreshIo: Sync {
    type Binding: Sync;
    type Transport: Sync;
    type Frame: Deref<Target = Value> + Send + Sync;
    type Error: Send;

    fn busy(&self) -> impl Future<Output = bool> + Send;
    fn safe_goal(&self, session: &str) -> impl Future<Output = Option<bool>> + Send;
    fn goal_absent(&self) -> impl Future<Output = bool> + Send;
    fn binding(&self) -> Option<&Self::Binding>;
    fn cwd(binding: &Self::Binding) -> &str;
    fn tools(&self, binding: &Self::Binding, transport: Option<&Self::Transport>) -> Result<Self::Frame, Self::Error>;
    fn close(&self, request: &ContextRequest<'_>) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn load(&self, request: &ContextRequest<'_>) -> impl Future<Output = Result<Self::Frame, Self::Error>> + Send;
    fn settings(&self, session: &str, model: &str, effort: ReasoningEffort, permission: PermissionLevel)
        -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn active_session_matches(&self, session: &str) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn refusal(reason: RefreshRefusal) -> Self::Error;
}

pub enum RefreshRefusal {
    Busy,
    MissingWriter,
    InvalidIdentity,
    ReloadBusy,
    LoadedDifferentSession,
    ActiveSessionChanged,
    Unconfirmed,
}

// formal: blocked — Refresh the exact original idle conversation and verify the returned identity. | Tokio, Serde JSON and typed refresh IO | Use the actual busy, goal, path, provider and loaded-session observations. Preserve the original prepare, append, close, load, reconfigure and confirmation order, including the redacted late failure. | hosted::acp::tests::context_refresh_tests::managed_context_null_goal_loads_exact_thread_and_settings_after_file_ack
pub async fn refresh<I, M>(
    io: &I,
    request: RefreshRequest<'_>,
    mode: &M,
) -> Result<(), M::Error>
where
    I: RefreshIo,
    M: Mode<Binding = I::Binding, Transport = I::Transport>,
    M::Error: From<I::Error>,
{
    let RefreshRequest {
        session,
        operation_sequence: _,
        readiness_receipt: _,
        guidance: _,
        previous_guidance: _,
        model,
        effort,
        permission,
        working_directory,
        service_origin,
    } = request;
    let busy = io.busy().await;
    let safe = if busy {
        None
    } else {
        io.safe_goal(session).await
    };
    if !context_refresh_admitted(busy, safe) {
        return Err(I::refusal(RefreshRefusal::Busy)
        .into());
    }
    let binding = io.binding().ok_or_else(|| I::refusal(RefreshRefusal::MissingWriter))?;
    let cwd = working_directory.unwrap_or_else(|| I::cwd(binding));
    if !context_refresh_identity_valid(cwd.as_bytes(), model.len()) {
        return Err(
            I::refusal(RefreshRefusal::InvalidIdentity).into(),
        );
    }
    let transport = mode.prepare(binding, &request).await?;
    let service = service_origin.is_some();
    let goal_absent = if service { Some(io.goal_absent().await) } else { None };
    if context_remote_probe_allowed(service, goal_absent) {
        mode.goal_absent(binding, session).await?;
    }
    let tools = io.tools(binding, transport.as_ref())?;
    mode.append(binding, &request).await?;
    // The native app-server retains MCP configuration for a live thread.
    // Unsubscribe first, then load its persisted ID. This neither stops the
    // sandbox process nor creates a new conversation or home.
    let refreshed = async {
        let busy = io.busy().await;
        let safe = if busy {
            None
        } else {
            io.safe_goal(session).await
        };
        if !context_refresh_admitted(busy, safe) {
            return Err(I::refusal(RefreshRefusal::ReloadBusy)
            .into());
        }
        io.close(&ContextRequest::Close { session_id: session }).await?;
        let loaded = io.load(&ContextRequest::Load {
            session_id: session, cwd, mcp_servers: &tools,
        }).await?;
        if !context_loaded_session_matches(
            session, loaded.get("sessionId").and_then(serde_json::Value::as_str)
        ) {
            return Err(I::refusal(RefreshRefusal::LoadedDifferentSession)
            .into());
        }
        io.settings(session, model, effort, permission)
            .await?;
        if !io.active_session_matches(session).await? {
            return Err(I::refusal(RefreshRefusal::ActiveSessionChanged)
            .into());
        }
        if let Some(transport) = &transport {
            mode.confirm(binding, transport, &request).await?;
        }
        Ok(())
    }
    .await;
    refreshed.map_err(|_error: M::Error| {
        // Native MCP failures can echo descriptors carrying credentials.
        I::refusal(RefreshRefusal::Unconfirmed).into()
    })
}
