//! A control-plane tool connection, kept outside retained launch/home payloads.
//! The source must prove the exact owned Agent and runtime before returning a binding.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_access_tools_binding {
    () => {

use super::HostedAdapter;
use crate::{AdapterError, AgentOpenRequest, RuntimeCredential, RuntimeHandle};

/// The exact v4 effect and the caller's durable attachment request.
pub struct NumberedAccessToolOpen<'a> {
    pub attachment: &'a AgentOpenRequest,
    pub payload_sha256: &'a str,
    pub provenance: &'a crate::wire::v4::MutationProvenance,
    pub authority_fence: u64,
}

tokio::task_local! {
    static NUMBERED_ACCESS_TOOL_REQUEST: AgentOpenRequest;
}

/// Bind the durable attachment request to the numbered Open or Restart call.
// formal: blocked — Bind the actual numbered attachment within the supplied future. | Tokio task-local scope | Store the original attachment for the mutation only. | hosted::access_tools::numbered_tests::numbered_open_confirms_only_the_exact_runtime_receipt
pub async fn with_numbered_access_tool_request<F: std::future::Future>(
    attachment: AgentOpenRequest,
    mutation: F,
) -> F::Output {
    NUMBERED_ACCESS_TOOL_REQUEST
        .scope(attachment, mutation)
        .await
}

// formal: blocked — Clone the active numbered attachment when present. | Tokio task-local lookup | The supplied scope owns the original request. | hosted::access_tools::numbered_tests::numbered_open_confirms_only_the_exact_runtime_receipt
fn numbered_access_tool_request() -> Option<AgentOpenRequest> {
    NUMBERED_ACCESS_TOOL_REQUEST.try_with(Clone::clone).ok()
}

// formal: blocked — Serialize the actual typed payload, sort JSON object fields, then hash the resulting bytes. | Serde and sha2 | Keep the exact original canonical JSON and SHA-256 encoding. | hosted::access_tools::numbered_tests::numbered_open_confirms_only_the_exact_runtime_receipt
fn numbered_payload_digest<T: serde::Serialize>(payload: &T) -> crate::Result<String> {
    use sha2::{Digest, Sha256};

    let mut value = serde_json::to_value(payload).map_err(|_| invalid())?;
    value.sort_all_objects();
    let bytes = serde_json::to_vec(&value).map_err(|_| invalid())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

#[derive(Clone, PartialEq, Eq)]
pub struct HostedAccessToolBinding {
    endpoint: String,
    credential: RuntimeCredential,
    runtime: RuntimeHandle,
    agent: crate::AgentSlot,
    request_sha256: String,
    authority_fence: u64,
    retained_conversation: Option<String>,
    prepared_conversation: Option<String>,
    reopened_conversation: Option<String>,
}

impl std::fmt::Debug for HostedAccessToolBinding {
    // formal: no decision — Emit the original fixed redacted diagnostic.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostedAccessToolBinding(<protected>)")
    }
}

impl HostedAccessToolBinding {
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
            ToolKind::Access, credential.expose().as_bytes(), authority_fence,
            retained_conversation.as_deref().map(str::as_bytes),
            || request.has_valid_sha256(),
        ) {
            return Err(invalid());
        }
        endpoint.set_path("/api/v1/agent-tools");
        Ok(Self {
            endpoint: endpoint.to_string(),
            credential,
            runtime,
            agent: request.options.slot.clone(),
            request_sha256: request.request_sha256.clone(),
            authority_fence,
            retained_conversation,
            prepared_conversation: None,
            reopened_conversation: None,
        })
    }

    /// Trusted source only: an exclusively claimed, never-prompted prepared
    /// conversation may install its first owner tool binding. The source must
    /// prove the durable preparation/adoption receipt, exact runtime boot,
    /// request and conversation, and absence of any admitted owner turn.
    /// This is not authority to reconfigure an existing owner's conversation.
    // formal: core — Check the actual retained and other conversation before storing the prepared identity. | hosted::tool_binding_policy::tool_rebind_conversation
    pub fn with_prepared_conversation(mut self, conversation: &str) -> crate::Result<Self> {
        if !cma_sandbox_adapter::tool_binding_policy::tool_rebind_conversation(
            self.retained_conversation.as_deref(), self.reopened_conversation.as_deref(), conversation.as_bytes(),
        ) {
            return Err(invalid());
        }
        self.prepared_conversation = Some(conversation.into());
        Ok(self)
    }

    /// Trusted source only: a settled Sandbox reopen attachment on a newly bound
    /// idle runtime may rebind its held conversation once to install `cma_access`.
    // formal: core — Check the actual retained and other conversation before storing the reopened identity. | hosted::tool_binding_policy::tool_rebind_conversation
    pub fn with_reopened_conversation(mut self, conversation: &str) -> crate::Result<Self> {
        if !cma_sandbox_adapter::tool_binding_policy::tool_rebind_conversation(
            self.retained_conversation.as_deref(), self.prepared_conversation.as_deref(), conversation.as_bytes(),
        ) {
            return Err(invalid());
        }
        self.reopened_conversation = Some(conversation.into());
        Ok(self)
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

    // formal: core — Match the exact reopened conversation retained in the binding. | hosted::tool_binding_policy::tool_retained_conversation_matches
    pub(super) fn reopened_for(&self, conversation: &str) -> bool {
        cma_sandbox_adapter::tool_binding_policy::tool_retained_conversation_matches(self.reopened_conversation.as_deref(), conversation)
    }

    // formal: core — Require an exact conversation in either of the two original rebind fields. | hosted::tool_binding_policy::tool_rebound_conversation_matches
    pub(super) fn rebinds(&self, conversation: &str) -> bool {
        cma_sandbox_adapter::tool_binding_policy::tool_rebound_conversation_matches(self.prepared_conversation.as_deref(), self.reopened_conversation.as_deref(), conversation)
    }

    // formal: blocked — Serialize the typed MCP server descriptor with the original endpoint and bearer. | ACP schema and Serde | Preserve the actual endpoint and authorization header. | tool_binding_policy::tool_binding_checks_the_original_inputs
    pub(super) fn acp_server(&self) -> serde_json::Value {
        use agent_client_protocol_schema::v1::{HttpHeader, McpServer, McpServerHttp};
        let server = McpServer::Http(McpServerHttp::new("cma_access", &self.endpoint).headers(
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

    // formal: no decision — Copy the actual installed endpoint and credential into the startup tool descriptor.
    pub(super) fn startup_tool(&self) -> crate::wire::AgentStartupAccessTool {
        crate::wire::AgentStartupAccessTool::new(self.endpoint.clone(), self.credential.clone())
    }

    // formal: blocked — Admit the original nine-field snapshot before initializing the shared binding. | Ingress allocation planning and admission | Preserve all actual field sizes, the data class and the original admission error. | hosted::acp_access_tool_tests::access_tool_is_negotiated_for_new_and_resumed_conversations
    pub(super) fn clone_admitted(
        &self,
        policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<crate::ingress_budget::SharedOwned<Self>, crate::ingress_budget::AdmissionRefusal>
    {
        use crate::ingress_budget::{sizing, AllocationPlan, IngressClass};
        // Derived Clone copies each String at its length. All other fields are
        // inline; the shared payload and custody headers have separate space.
        let plan = AllocationPlan::checked(
            "installed access binding snapshot",
            &[
                self.endpoint.len(),
                self.credential.expose().len(),
                self.runtime.0.len(),
                self.agent.0.len(),
                self.request_sha256.len(),
                self.retained_conversation.as_ref().map_or(0, String::len),
                self.prepared_conversation.as_ref().map_or(0, String::len),
                self.reopened_conversation.as_ref().map_or(0, String::len),
                sizing::shared_owner_bytes::<Self>(),
            ],
        )?;
        Ok(policy
            .admit(IngressClass::Data, plan)?
            .initialize(|| self.clone()))
    }
}

/// Resolve an access-request capability from current Agent/runtime authority.
/// This credential can request owner consent; it cannot change any service grant.
#[async_trait::async_trait]
pub trait HostedAccessToolSource: Send + Sync {
    async fn resolve(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        authority_fence: u64,
    ) -> crate::Result<Option<HostedAccessToolBinding>>;

    /// Persist only after the actual handshake and exact launch receipt pass.
    /// A failed/unknown open cannot be recorded as installed tool configuration.
    async fn confirm_open(
        &self,
        binding: &HostedAccessToolBinding,
        conversation: &str,
    ) -> crate::Result<()>;

    /// Verify the exact numbered dispatch before enrolling its consent tool.
    // formal: no decision — Return the original unconditional unsupported default response.
    async fn resolve_numbered(
        &self,
        _runtime: &RuntimeHandle,
        _open: &NumberedAccessToolOpen<'_>,
    ) -> crate::Result<Option<HostedAccessToolBinding>> {
        Err(AdapterError::Unsupported(
            "numbered access tool enrollment is unavailable".into(),
        ))
    }

    /// Confirm the enrolled binding after the native startup receipt has been verified.
    // formal: no decision — Return the original unconditional unsupported default response.
    async fn confirm_numbered_open(
        &self,
        _binding: &HostedAccessToolBinding,
        _open: &NumberedAccessToolOpen<'_>,
        _conversation: &str,
    ) -> crate::Result<()> {
        Err(AdapterError::Unsupported(
            "numbered access tool confirmation is unavailable".into(),
        ))
    }

    /// The source admits its future, working copies and returned binding before
    /// allocation. Unsupported producers refuse before invoking legacy work.
    // formal: no decision — Return the original unconditional unsupported default response.
    fn prepare_transport_admitted<'a>(
        &'a self,
        _binding: &'a HostedAccessToolBinding,
        _origin: &'a str,
        _conversation: &'a str,
        _operation_sequence: u64,
        _policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<
        crate::ingress_budget::AdmittedOperation<'a, HostedAccessToolBinding>,
        crate::ingress_budget::AdmittedError,
    > {
        Err(crate::ingress_budget::AdmittedError::Unsupported(
            "retained tool transport source has no admitted preparation",
        ))
    }

    /// Confirmation preserves the existing authority and durable intent checks;
    /// its result or failure must retain all source allocation custody.
    // formal: no decision — Return the original unconditional unsupported default response.
    fn confirm_transport_admitted<'a>(
        &'a self,
        _binding: &'a HostedAccessToolBinding,
        _conversation: &'a str,
        _operation_sequence: u64,
        _policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<
        crate::ingress_budget::AdmittedOperation<'a, ()>,
        crate::ingress_budget::AdmittedError,
    > {
        Err(crate::ingress_budget::AdmittedError::Unsupported(
            "retained tool transport source has no admitted confirmation",
        ))
    }

    /// Resolve only a durable, fenced idle maintenance intent. A requested URL
    /// alone never grants authority to replace a retained tool connection.
    // formal: no decision — Return the original unconditional unsupported default response.
    async fn prepare_transport(
        &self,
        _binding: &HostedAccessToolBinding,
        _origin: &str,
        _conversation: &str,
        _operation_sequence: u64,
    ) -> crate::Result<HostedAccessToolBinding> {
        Err(AdapterError::Unsupported(
            "retained tool transport migration is unavailable".into(),
        ))
    }

    /// Confirm only after the same native conversation acknowledged its new
    /// tools and retained settings. Unknown results replay the durable intent.
    // formal: no decision — Return the original unconditional unsupported default response.
    async fn confirm_transport(
        &self,
        _binding: &HostedAccessToolBinding,
        _conversation: &str,
        _operation_sequence: u64,
    ) -> crate::Result<()> {
        Err(AdapterError::Unsupported(
            "retained tool transport migration is unavailable".into(),
        ))
    }
}


// formal: no decision — Return the original fixed binding refusal.
fn invalid() -> AdapterError {
    AdapterError::Rejected("access tool connection binding is invalid".into())
}

pub(super) struct StartupAccess<'a, T> {
    source: &'a dyn HostedAccessToolSource,
    attachment: AgentOpenRequest,
    payload_sha256: String,
    provenance: &'a crate::wire::v4::MutationProvenance,
    authority_fence: u64,
    binding: HostedAccessToolBinding,
    pub(super) transport: crate::wire::FencedRequest<T>,
}

impl<T> StartupAccess<'_, T> {
    // formal: no decision — Borrow the actual attachment, payload, provenance and fence.
    fn identity(&self) -> NumberedAccessToolOpen<'_> {
        NumberedAccessToolOpen {
            attachment: &self.attachment,
            payload_sha256: &self.payload_sha256,
            provenance: self.provenance,
            authority_fence: self.authority_fence,
        }
    }

    // formal: no decision — Confirm the original binding and conversation through the existing source call.
    pub(super) async fn confirm(&self, conversation: &str) -> crate::Result<()> {
        let identity = self.identity();
        super::confirm_agent_tool(|| {
            self.source
                .confirm_numbered_open(&self.binding, &identity, conversation)
        })
        .await
    }
}

// formal: core — Sequence the numbered startup admission using the actual request, source, provenance and retained conversation. | hosted::tool_binding_policy::numbered_access_startup_admission
pub(super) async fn startup_access<'a, T: Clone + serde::Serialize>(
    adapter: &'a HostedAdapter,
    handle: &RuntimeHandle,
    request: &'a crate::wire::FencedRequest<T>,
    (effect, slot, conversation): (&str, &crate::AgentSlot, Option<&str>),
) -> crate::Result<Option<StartupAccess<'a, T>>> {
    use cma_sandbox_adapter::tool_binding_policy::{
        numbered_access_authority, numbered_access_resume_allowed, numbered_access_startup_admission,
        NumberedStartupFacts::*, NumberedStartupPlan::*,
    };
    let invalid = || AdapterError::Rejected("invalid numbered access tool authority".into());
    if numbered_access_startup_admission(SuppliedTool(request.startup_access_tool.is_some())) == Refuse {
        return Err(invalid());
    }
    let source = adapter.access_tools.as_deref();
    let attachment = numbered_access_tool_request();
    if numbered_access_startup_admission(SourceAndAttachment { source: source.is_some(), attachment: attachment.is_some() }) == Skip {
        return Ok(None);
    }
    let source = source.expect("a numbered access source was observed");
    let attachment = attachment.expect("a numbered attachment was observed");
    if numbered_access_startup_admission(MatchingAuthority(numbered_access_authority(
        &attachment.operation_id, effect, attachment.options.slot.as_str(), slot.as_str(),
        attachment.resume_conversation.as_deref(), conversation, || attachment.has_valid_sha256(),
    ))) == Refuse {
        return Err(invalid());
    }
    adapter
        .validate_options(handle, &attachment.options)
        .await?;
    if numbered_access_startup_admission(OwnCredential(attachment.options.own_credential)) == Skip {
        return Ok(None);
    }
    let payload_sha256 = numbered_payload_digest(&request.request)?;
    let provenance = request.provenance.as_ref();
    if numbered_access_startup_admission(Provenance(provenance.is_some())) == Refuse {
        return Err(invalid());
    }
    let provenance = provenance.expect("numbered startup provenance was observed");
    let identity = NumberedAccessToolOpen {
        attachment: &attachment,
        payload_sha256: &payload_sha256,
        provenance,
        authority_fence: request.authority_fence,
    };
    let binding = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        source.resolve_numbered(handle, &identity),
    )
    .await
    .map_err(|_| AdapterError::Unavailable("numbered access tool enrollment timed out".into()))??;
    if numbered_access_startup_admission(Binding(binding.is_some())) == Skip {
        return Ok(None);
    }
    let binding = binding.expect("a resolved numbered access binding was observed");
    binding.require_request(handle, &attachment, request.authority_fence)?;
    if numbered_access_startup_admission(MatchingConversation(numbered_access_resume_allowed(
        conversation, binding.retained_conversation.as_deref(), binding.reopened_conversation.as_deref(),
    ))) == Refuse {
        return Err(invalid());
    }
    let mut transport = request.clone();
    transport.startup_access_tool = Some(binding.startup_tool());
    Ok(Some(StartupAccess {
        source,
        attachment,
        payload_sha256,
        provenance,
        authority_fence: request.authority_fence,
        binding,
        transport,
    }))
}

#[cfg(test)]
#[path = "access_tools/numbered_tests.rs"]
mod numbered_tests;
    };
}
