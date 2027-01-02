//! A control-plane tool connection, kept outside retained launch/home payloads.
//! The source must prove the exact owned Agent and runtime before returning a binding.

use super::HostedAdapter;
use crate::{AdapterError, AgentOpenRequest, RuntimeCredential, RuntimeHandle};
use cma_runtime_wire::open_agent_plan::{
    startup_binding_conversation, startup_binding_identity, StartupBindingIdentity,
};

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
pub async fn with_numbered_access_tool_request<F: std::future::Future>(
    attachment: AgentOpenRequest,
    mutation: F,
) -> F::Output {
    NUMBERED_ACCESS_TOOL_REQUEST
        .scope(attachment, mutation)
        .await
}

fn numbered_access_tool_request() -> Option<AgentOpenRequest> {
    NUMBERED_ACCESS_TOOL_REQUEST.try_with(Clone::clone).ok()
}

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
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostedAccessToolBinding(<protected>)")
    }
}

impl HostedAccessToolBinding {
    /// Safe exact scope for the source's durable successful-open receipt.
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
    pub fn new(
        control_plane_origin: &str,
        credential: RuntimeCredential,
        runtime: RuntimeHandle,
        request: &AgentOpenRequest,
        authority_fence: u64,
        retained_conversation: Option<String>,
    ) -> crate::Result<Self> {
        let mut endpoint = url::Url::parse(control_plane_origin).map_err(|_| invalid())?;
        if endpoint.scheme() != "https"
            || endpoint.host_str().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
            || !matches!(endpoint.path(), "" | "/")
            || !valid_tool_credential(credential.expose())
            || authority_fence == 0
            || !request.has_valid_sha256()
            || retained_conversation.as_deref().is_some_and(|id| {
                id.is_empty() || id.len() > 512 || id.chars().any(char::is_control)
            })
        {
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
    pub fn with_prepared_conversation(mut self, conversation: &str) -> crate::Result<Self> {
        if self.retained_conversation.is_some()
            || self.reopened_conversation.is_some()
            || conversation.is_empty()
            || conversation.len() > 512
            || conversation.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        self.prepared_conversation = Some(conversation.into());
        Ok(self)
    }

    /// Trusted source only: a settled Sandbox reopen attachment on a newly bound
    /// idle runtime may rebind its held conversation once to install `cma_access`.
    pub fn with_reopened_conversation(mut self, conversation: &str) -> crate::Result<Self> {
        if self.retained_conversation.is_some()
            || self.prepared_conversation.is_some()
            || conversation.is_empty()
            || conversation.len() > 512
            || conversation.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        self.reopened_conversation = Some(conversation.into());
        Ok(self)
    }

    pub(super) fn require_request(
        &self,
        runtime: &RuntimeHandle,
        request: &AgentOpenRequest,
        authority_fence: u64,
    ) -> crate::Result<()> {
        if !startup_binding_identity(
            StartupBindingIdentity {
                runtime: runtime.as_str(),
                slot: request.options.slot.as_str(),
                request_sha256: &request.request_sha256,
                authority_fence,
            },
            StartupBindingIdentity {
                runtime: self.runtime.as_str(),
                slot: self.agent.as_str(),
                request_sha256: &self.request_sha256,
                authority_fence: self.authority_fence,
            },
        ) {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn retained_for(&self, conversation: &str) -> bool {
        self.retained_conversation.as_deref() == Some(conversation)
    }

    pub(super) fn prepared_for(&self, conversation: &str) -> bool {
        self.prepared_conversation.as_deref() == Some(conversation)
    }

    pub(super) fn reopened_for(&self, conversation: &str) -> bool {
        self.reopened_conversation.as_deref() == Some(conversation)
    }

    pub(super) fn rebinds(&self, conversation: &str) -> bool {
        self.prepared_for(conversation) || self.reopened_for(conversation)
    }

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

    pub(super) fn acp_server_plan(&self) -> crate::Result<crate::ingress_budget::AllocationPlan> {
        super::acp::ingress::identity::http_descriptor_plan(
            self.endpoint.len(),
            Some(self.credential.expose().len()),
        )
    }

    pub(super) fn startup_tool(&self) -> crate::wire::AgentStartupAccessTool {
        crate::wire::AgentStartupAccessTool::new(self.endpoint.clone(), self.credential.clone())
    }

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

fn valid_tool_credential(value: &str) -> bool {
    value.strip_prefix("cma_at_").is_some_and(|suffix| {
        suffix.len() == 64
            && suffix
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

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
    fn identity(&self) -> NumberedAccessToolOpen<'_> {
        NumberedAccessToolOpen {
            attachment: &self.attachment,
            payload_sha256: &self.payload_sha256,
            provenance: self.provenance,
            authority_fence: self.authority_fence,
        }
    }

    pub(super) async fn confirm(&self, conversation: &str) -> crate::Result<()> {
        let identity = self.identity();
        super::tool_confirmation::confirm(|| {
            self.source
                .confirm_numbered_open(&self.binding, &identity, conversation)
        })
        .await
    }
}

pub(super) async fn startup_access<'a, T: Clone + serde::Serialize>(
    adapter: &'a HostedAdapter,
    handle: &RuntimeHandle,
    request: &'a crate::wire::FencedRequest<T>,
    (effect, slot, conversation): (&str, &crate::AgentSlot, Option<&str>),
) -> crate::Result<Option<StartupAccess<'a, T>>> {
    use cma_runtime_wire::open_agent_plan::{
        startup_enrollment_request, NumberedOpenIdentity, StartupEnrollmentRequest,
    };

    let invalid = || AdapterError::Rejected("invalid numbered access tool authority".into());
    let mut source = None;
    let mut attachment = None;
    if request.startup_access_tool.is_none() {
        source = adapter.access_tools.as_deref();
        attachment = numbered_access_tool_request();
    }
    let expected = NumberedOpenIdentity {
        operation: effect,
        slot: slot.as_str(),
        previous_conversation: conversation,
    };
    let mut computed = None;
    loop {
        let offered = attachment.as_ref().map(|attachment| {
            (
                NumberedOpenIdentity {
                    operation: &attachment.operation_id,
                    slot: attachment.options.slot.as_str(),
                    previous_conversation: attachment.resume_conversation.as_deref(),
                },
                attachment,
            )
        });
        let digests = computed
            .as_deref()
            .zip(attachment.as_ref())
            .map(|(computed, attachment)| (attachment.request_sha256.as_str(), computed));
        match startup_enrollment_request(
            request.startup_access_tool.as_ref(),
            source,
            expected,
            offered,
            digests,
        ) {
            StartupEnrollmentRequest::Bypass => return Ok(None),
            StartupEnrollmentRequest::Refuse => return Err(invalid()),
            StartupEnrollmentRequest::ReadDigest(request) => {
                computed = Some(request.computed_sha256())
            }
            StartupEnrollmentRequest::ValidateOptions(_) => break,
        }
    }
    let source = source.expect("admitted enrollment has a source");
    let attachment = attachment.expect("admitted enrollment has its original request");
    adapter
        .validate_options(handle, &attachment.options)
        .await?;
    if attachment.options.own_credential {
        return Ok(None);
    }
    let payload_sha256 = numbered_payload_digest(&request.request)?;
    let provenance = request.provenance.as_ref().ok_or_else(invalid)?;
    let identity = NumberedAccessToolOpen {
        attachment: &attachment,
        payload_sha256: &payload_sha256,
        provenance,
        authority_fence: request.authority_fence,
    };
    let Some(binding) = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        source.resolve_numbered(handle, &identity),
    )
    .await
    .map_err(|_| AdapterError::Unavailable("numbered access tool enrollment timed out".into()))??
    else {
        return Ok(None);
    };
    binding.require_request(handle, &attachment, request.authority_fence)?;
    if !startup_binding_conversation(
        conversation,
        binding.retained_conversation.as_deref(),
        binding.reopened_conversation.as_deref(),
    ) {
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
