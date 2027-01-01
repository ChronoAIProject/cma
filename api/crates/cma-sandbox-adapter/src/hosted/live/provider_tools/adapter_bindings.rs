//! Keep the existing Hosted provider source and ingress boundaries.
use crate::{AdapterError, AgentOpenRequest, RuntimeHandle, ToolProxyRequest, ToolProxyStatus};
use cma_sandbox_adapter::hosted_provider_binding::{ProviderToolBinding, ProviderToolBindingError};

#[path = "transport_binding.rs"]
mod transport;

pub use cma_sandbox_adapter::hosted_provider_binding::HostedToolOpenReceipt;

#[repr(transparent)]
#[derive(Clone, PartialEq, Eq)]
pub struct HostedProviderToolBinding(ProviderToolBinding);

impl std::fmt::Debug for HostedProviderToolBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostedProviderToolBinding(<protected>)")
    }
}

impl HostedProviderToolBinding {
    /// Only a trusted source may construct this after checking exact binding,
    /// conversation reservation, Agent creation, profile and runtime authority.
    // formal: blocked — Preserve the existing binding constructor and its exact error conversion. | Typed Adapter binding and Wire errors | Pass the original authority, proxy, request and retained receipt. | binding_preserves_the_original_authority_refusal
    pub fn new(
        provenance_sha256: String,
        runtime: RuntimeHandle,
        request: AgentOpenRequest,
        authority_fence: u64,
        proxy: ToolProxyRequest,
        retained: Option<HostedToolOpenReceipt>,
    ) -> crate::Result<Self> {
        ProviderToolBinding::new(
            provenance_sha256,
            runtime,
            request,
            authority_fence,
            proxy,
            retained,
        )
        .map(Self)
        .map_err(binding_error)
    }

    // formal: no decision — Return the original binding scope.
    pub fn scope(&self) -> (&RuntimeHandle, &AgentOpenRequest, u64, &ToolProxyRequest) {
        self.0.scope()
    }

    // formal: no decision — Borrow the currently observed supervisor status.
    pub fn observed(&self) -> Option<&ToolProxyStatus> {
        self.0.observed()
    }

    // formal: no decision — Borrow the retained provenance.
    pub fn provenance_sha256(&self) -> &str {
        self.0.provenance_sha256()
    }

    /// The adapter obtains the live supervisor observation before opening or confirming tools.
    // formal: blocked — Forward the live supervisor status and preserve its original validation error. | Cross-crate Wire status contract | The Adapter verifies the actual status against the retained proxy. | provider_tools_use_only_the_verified_local_proxy_for_new_and_loaded_conversations
    pub fn observe(&mut self, status: ToolProxyStatus) -> crate::Result<()> {
        self.0.observe(status).map_err(Into::into)
    }

    // formal: blocked — Match the existing conversation only after the Adapter validates the original observed boot. | Cross-crate retained tool binding | Send the actual conversation to provider_binding_rejoin through the existing binding. | rejoin_requires_an_exact_successful_tool_open_in_the_same_runtime_process
    pub(super) fn retained_for(&self, conversation: &str) -> bool {
        self.0.retained_for(conversation)
    }

    // formal: blocked — Render the original typed ACP descriptor and optional relay authorization header. | ACP descriptor and Serde | Use the Adapter provider_tool_descriptor input and preserve the original protocol shape. | provider_tools_use_only_the_verified_local_proxy_for_new_and_loaded_conversations
    pub(super) fn acp_server(&self) -> serde_json::Value {
        use agent_client_protocol_schema::v1::{HttpHeader, McpServer, McpServerHttp};
        let (endpoint, credential) = self.0.descriptor();
        let server = McpServerHttp::new("cmaeg", endpoint);
        let server = if let Some(credential) = credential {
            server.headers(vec![HttpHeader::new(
                "Authorization",
                format!("Bearer {}", credential.expose()),
            )])
        } else {
            server
        };
        serde_json::to_value(McpServer::Http(server)).expect("typed MCP descriptor serializes")
    }

    // formal: blocked — Calculate the allocation plan from the same endpoint and credential as the ACP descriptor. | Typed ACP ingress sizing and opaque credential text | Preserve the original lengths returned for the selected provider_tool_descriptor. | admitted_tool_binding_is_shared_through_installation_and_repeated_preparation
    pub(super) fn acp_server_plan(&self) -> crate::Result<crate::ingress_budget::AllocationPlan> {
        let (endpoint, credential) = self.0.descriptor();
        super::acp::ingress::identity::http_descriptor_plan(
            endpoint.len(),
            credential.map(|credential| credential.expose().len()),
        )
    }

    // formal: blocked — Admit the original owned binding before cloning. | ACP ingress allocator | Charge all retained component lengths plus the same shared allocation overhead before copying. | admitted_tool_binding_is_shared_through_installation_and_repeated_preparation
    pub(super) fn clone_admitted(
        &self,
        policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<crate::ingress_budget::SharedOwned<Self>, crate::ingress_budget::AdmissionRefusal>
    {
        use crate::ingress_budget::{sizing, AllocationPlan, IngressClass};
        let mut lengths = [0; 20];
        lengths[..19].copy_from_slice(&self.0.clone_component_lengths());
        lengths[19] = sizing::shared_owner_bytes::<Self>();
        let plan = AllocationPlan::checked("installed provider binding snapshot", &lengths)?;
        Ok(policy
            .admit(IngressClass::Data, plan)?
            .initialize(|| self.clone()))
    }
}

// formal: blocked — Convert the original provider authority or Wire error into the Layer 3 public error. | Cross-crate Adapter and Wire errors | Keep the existing authority refusal and propagate the original typed Wire error. | binding_preserves_the_original_authority_refusal
fn binding_error(error: ProviderToolBindingError) -> AdapterError {
    match error {
        ProviderToolBindingError::Authority => {
            AdapterError::Rejected("provider tool attachment authority is invalid".into())
        }
        ProviderToolBindingError::Wire(error) => error.into(),
    }
}

#[cfg(test)]
mod binding_boundary {
    use super::*;
    use crate::RuntimeOptions;

    #[test]
    fn binding_preserves_the_original_authority_refusal() {
        let proxy = ToolProxyRequest {
            sandbox_id: "sandbox".to_owned(),
            generation: 7,
            endpoint: "https://fixture.example.test/mcp".to_owned(),
            credential_generation: 1,
        };
        let request = AgentOpenRequest::new("open", RuntimeOptions::default(), None);
        let result = |provenance, fence, proxy| {
            HostedProviderToolBinding::new(
                provenance,
                RuntimeHandle::new("runtime"),
                request.clone(),
                fence,
                proxy,
                None,
            )
        };
        assert_eq!(
            result("wrong".to_owned(), 0, proxy.clone()).unwrap_err(),
            AdapterError::Rejected("provider tool attachment authority is invalid".into()),
        );
        assert_eq!(
            result(
                "wrong".to_owned(),
                0,
                ToolProxyRequest {
                    endpoint: "invalid origin".into(),
                    ..proxy.clone()
                }
            )
            .unwrap_err(),
            AdapterError::Rejected("runtime tool endpoint observation is invalid".into()),
        );
        let exact = result("a".repeat(64), 7, proxy).unwrap();
        assert_eq!(
            format!("{exact:?}"),
            "HostedProviderToolBinding(<protected>)"
        );
    }
}

#[async_trait::async_trait]
pub trait HostedProviderToolSource: Send + Sync {
    async fn resolve(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        authority_fence: u64,
    ) -> crate::Result<Option<HostedProviderToolBinding>>;

    /// Called only after the runtime observation, handshake and exact launch
    /// receipt pass. Recheck current authority before retaining this proof.
    async fn confirm_open(
        &self,
        binding: &HostedProviderToolBinding,
        conversation: &str,
    ) -> crate::Result<()>;

    /// The source admits its future, working copies and returned binding before
    /// allocation. Unsupported producers refuse before invoking legacy work.
    fn prepare_transport_admitted<'a>(
        &'a self,
        _binding: &'a HostedProviderToolBinding,
        _origin: &'a str,
        _conversation: &'a str,
        _operation_sequence: u64,
        _policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<
        crate::ingress_budget::AdmittedOperation<'a, HostedProviderToolBinding>,
        crate::ingress_budget::AdmittedError,
    > {
        Err(crate::ingress_budget::AdmittedError::Unsupported(
            "provider tool transport source has no admitted preparation",
        ))
    }

    /// Confirmation preserves the existing authority and durable intent checks;
    /// its result or failure must retain all source allocation custody.
    fn confirm_transport_admitted<'a>(
        &'a self,
        _binding: &'a HostedProviderToolBinding,
        _conversation: &'a str,
        _operation_sequence: u64,
        _policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<
        crate::ingress_budget::AdmittedOperation<'a, ()>,
        crate::ingress_budget::AdmittedError,
    > {
        Err(crate::ingress_budget::AdmittedError::Unsupported(
            "provider tool transport source has no admitted confirmation",
        ))
    }

    /// Only a durable, fenced idle maintenance intent may change transport.
    async fn prepare_transport(
        &self,
        _binding: &HostedProviderToolBinding,
        _origin: &str,
        _conversation: &str,
        _operation_sequence: u64,
    ) -> crate::Result<HostedProviderToolBinding> {
        Err(AdapterError::Unsupported(
            "provider tool transport migration is unavailable".into(),
        ))
    }

    /// Persist installation only after the same native conversation reloads.
    async fn confirm_transport(
        &self,
        _binding: &HostedProviderToolBinding,
        _conversation: &str,
        _operation_sequence: u64,
    ) -> crate::Result<()> {
        Err(AdapterError::Unsupported(
            "provider tool transport migration is unavailable".into(),
        ))
    }
}
