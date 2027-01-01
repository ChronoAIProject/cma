//! A control-plane tool connection, kept outside retained launch/home payloads.
//! The source must prove channel-created provenance before returning a binding.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_channel_tools_binding {
    () => {

use crate::{AdapterError, AgentOpenRequest, RuntimeCredential, RuntimeHandle};

#[derive(Clone, PartialEq, Eq)]
pub struct HostedChannelToolBinding {
    endpoint: String,
    credential: RuntimeCredential,
    runtime: RuntimeHandle,
    agent: crate::AgentSlot,
    request_sha256: String,
    authority_fence: u64,
    retained_conversation: Option<String>,
}

impl std::fmt::Debug for HostedChannelToolBinding {
    // formal: no decision — Emit the original fixed redacted diagnostic.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostedChannelToolBinding(<protected>)")
    }
}

impl HostedChannelToolBinding {
    /// Safe exact scope for the source's durable successful-open receipt.
    // formal: no decision — Borrow the original durable binding scope fields.
    pub fn scope(&self) -> (&RuntimeHandle, &crate::AgentSlot, &str, u64) {
        (
            &self.runtime,
            &self.agent,
            &self.request_sha256,
            self.authority_fence,
        )
    }

    /// Trusted source only: the bearer is a CMA tool capability, never a NyxID
    /// key. It must resolve to this exact Agent creation and runtime incarnation.
    /// `retained_conversation` requires a durable successful tool-open receipt
    /// for that same incarnation; the requested resume ID alone is insufficient.
    // formal: core — Check the exact parsed origin, credential, fence, request checksum and retained conversation before building the binding. | hosted::tool_binding_policy::tool_binding_authorized
    pub fn new(
        control_plane_origin: &str,
        credential: RuntimeCredential,
        runtime: RuntimeHandle,
        request: &AgentOpenRequest,
        authority_fence: u64,
        retained_conversation: Option<String>,
    ) -> crate::Result<Self> {
        let mut endpoint = url::Url::parse(control_plane_origin).map_err(|_| invalid())?;
        use cma_sandbox_adapter::tool_binding_policy::{tool_binding_authorized, ToolKind};
        if !tool_binding_authorized(
            cma_sandbox_adapter::provider_relay_policy::RelayOrigin {
                scheme: endpoint.scheme(),
                host: endpoint.host_str(),
                username: endpoint.username(),
                password: endpoint.password(),
                query: endpoint.query(),
                fragment: endpoint.fragment(),
                path: endpoint.path(),
            },
            ToolKind::Channel, credential.expose().as_bytes(), authority_fence,
            retained_conversation.as_deref().map(str::as_bytes),
            || request.has_valid_sha256(),
        ) {
            return Err(invalid());
        }
        endpoint.set_path("/api/v1/channel-tools");
        Ok(Self {
            endpoint: endpoint.to_string(),
            credential,
            runtime,
            agent: request.options.slot.clone(),
            request_sha256: request.request_sha256.clone(),
            authority_fence,
            retained_conversation,
        })
    }

    // formal: core — Require the complete actual runtime, Agent, request digest and authority fence. | hosted::tool_binding_policy::tool_scope_matches
    pub(super) fn require_request(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        authority_fence: u64,
    ) -> crate::Result<()> {
        use cma_sandbox_adapter::tool_binding_policy::{tool_scope_matches, ToolScope};
        if !tool_scope_matches(
            ToolScope { runtime: self.runtime.as_str(), agent: self.agent.as_str(), request: &self.request_sha256, fence: self.authority_fence },
            ToolScope { runtime: runtime.as_str(), agent: request.options.slot.as_str(), request: &request.request_sha256, fence: authority_fence },
        ) {
            return Err(invalid());
        }
        Ok(())
    }

    // formal: core — Compare the original installed conversation to the exact requested identity. | hosted::tool_binding_policy::tool_retained_conversation_matches
    pub(super) fn retained_for(&self, conversation: &str) -> bool {
        cma_sandbox_adapter::tool_binding_policy::tool_retained_conversation_matches(self.retained_conversation.as_deref(), conversation)
    }

    // formal: blocked — Serialize the typed MCP server descriptor with the original endpoint and bearer. | ACP schema and Serde | Preserve the actual endpoint and authorization header. | hosted::acp_channel_tool_tests::fresh_and_resumed_sessions_receive_only_explicit_negotiated_channel_tool
    pub(super) fn acp_server(&self) -> serde_json::Value {
        use agent_client_protocol_schema::v1::{HttpHeader, McpServer, McpServerHttp};
        let server = McpServer::Http(McpServerHttp::new("cma_channel", &self.endpoint).headers(
            vec![HttpHeader::new(
                "Authorization",
                format!("Bearer {}", self.credential.expose()),
            )],
        ));
        serde_json::to_value(server).expect("typed MCP HTTP descriptor serializes")
    }

    // formal: no decision — Forward the original endpoint and credential lengths to the descriptor admission plan.
    pub(super) fn acp_server_plan(&self) -> crate::Result<crate::ingress_budget::AllocationPlan> {
        super::acp::ingress::identity::http_descriptor_plan(
            self.endpoint.len(),
            Some(self.credential.expose().len()),
        )
    }
}

/// Resolve from current retained creation/allocation/authority records. Manual,
/// Trigger and unknown-origin Agents return None even when a bridge uses them.
/// Tool invocation authorization additionally binds the active channel input;
/// this connection capability never chooses a bot, recipient or reply key.
#[async_trait::async_trait]
pub trait HostedChannelToolSource: Send + Sync {
    async fn resolve(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        authority_fence: u64,
    ) -> crate::Result<Option<HostedChannelToolBinding>>;

    /// Persist only after the actual handshake and exact launch receipt pass.
    /// A failed/unknown open cannot be recorded as installed tool configuration.
    async fn confirm_open(
        &self,
        binding: &HostedChannelToolBinding,
        conversation: &str,
    ) -> crate::Result<()>;
}


// formal: no decision — Return the original fixed binding refusal.
fn invalid() -> AdapterError {
    AdapterError::Rejected("channel tool connection binding is invalid".into())
}
    };
}
