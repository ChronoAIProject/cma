//! Values, codecs and scoped attachment observations owned by the Hosted transport.

use super::provider_endpoint_policy::ProviderMutationRoute;
use super::sandbox_owner_policy::sandbox_owner_scope_matches;
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::runtime_failure::WireValueError;
use cma_runtime_wire::wire::v4;
use cma_runtime_wire::wire::FencedRequest;
use cma_runtime_wire::ConversationId;
use std::sync::{Arc, OnceLock};

/// Identity from the accepted mutation receipt for one retained conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostedAttachmentIdentity {
    pub runtime: RuntimeHandle,
    pub slot: AgentSlot,
    pub authority_fence: u64,
    pub boot_id: String,
    pub rt_op_id: String,
    pub conversation_id: ConversationId,
    pub stream_id: Option<uuid::Uuid>,
}

struct AttachmentContext {
    identity: HostedAttachmentIdentity,
    observed_stream: Option<Arc<OnceLock<uuid::Uuid>>>,
}

tokio::task_local! {
    static ATTACHMENT_CONTEXT: AttachmentContext;
    static MUTATION_HOME: (RuntimeHandle, String);
}

// formal: blocked — Carry the original mutation home through its task scope. | Tokio task-local storage | Install the exact Runtime handle and Home directory only while the supplied future runs. | hosted::provider_endpoint::tests::actual_attachment_and_mutation_home_scopes_are_isolated
pub async fn with_mutation_home<F: std::future::Future>(
    handle: &RuntimeHandle,
    home_directory: &str,
    mutation: F,
) -> F::Output {
    MUTATION_HOME
        .scope((handle.clone(), home_directory.to_owned()), mutation)
        .await
}

// formal: blocked — Return the task-local Home only for its original Runtime. | Tokio task-local storage | Apply sandbox_owner_scope_matches to the actual stored handle. | hosted::provider_endpoint::tests::actual_attachment_and_mutation_home_scopes_are_isolated
pub fn current_mutation_home(handle: &RuntimeHandle) -> Option<String> {
    MUTATION_HOME
        .try_with(|(target, home)| {
            sandbox_owner_scope_matches(handle.as_str(), Some(target.as_str()))
                .then(|| home.clone())
        })
        .ok()
        .flatten()
}

/// Carry accepted receipt identity through the hosted backend to the WebSocket.
// formal: blocked — Scope the exact accepted attachment identity to its caller. | Tokio task-local storage | Install the supplied receipt with no stream observer. | hosted::provider_endpoint::tests::actual_attachment_and_mutation_home_scopes_are_isolated
pub async fn with_hosted_attachment_identity<F: std::future::Future>(
    identity: HostedAttachmentIdentity,
    attachment: F,
) -> F::Output {
    ATTACHMENT_CONTEXT
        .scope(
            AttachmentContext {
                identity,
                observed_stream: None,
            },
            attachment,
        )
        .await
}

// formal: blocked — Scope the exact accepted attachment identity with its stream observer. | Tokio task-local storage | Keep the original stream observer for the supplied future. | hosted::provider_endpoint::tests::actual_attachment_and_mutation_home_scopes_are_isolated
pub async fn observe_attachment_stream<F: std::future::Future>(
    identity: HostedAttachmentIdentity,
    observed_stream: Arc<OnceLock<uuid::Uuid>>,
    attachment: F,
) -> F::Output {
    ATTACHMENT_CONTEXT
        .scope(
            AttachmentContext {
                identity,
                observed_stream: Some(observed_stream),
            },
            attachment,
        )
        .await
}

// formal: blocked — Read the actual accepted identity in the current task. | Tokio task-local storage | Return the original optional receipt while the scope is live. | hosted::provider_endpoint::tests::actual_attachment_and_mutation_home_scopes_are_isolated
pub fn current_attachment_identity() -> Option<HostedAttachmentIdentity> {
    ATTACHMENT_CONTEXT
        .try_with(|context| context.identity.clone())
        .ok()
}

// formal: blocked — Pin or compare the stream in the current attachment receipt. | Tokio task-local storage and OnceLock | Apply pinned_ready_stream_matches to the actual held and reported streams. | hosted::provider_endpoint::tests::actual_attachment_and_mutation_home_scopes_are_isolated
pub fn pin_attachment_stream(stream: uuid::Uuid) -> Result<(), WireValueError> {
    ATTACHMENT_CONTEXT.with(|context| {
        if let Some(observed) = &context.observed_stream {
            if !attachment_ready_policy::pinned_ready_stream_matches(
                observed.get_or_init(|| stream).as_u128(),
                stream.as_u128(),
            ) {
                return Err(WireValueError::Rejected(
                    "runtime Ready changed the pinned output stream".into(),
                ));
            }
        }
        Ok(())
    })
}

/// Contract-4 operations sent to an authenticated runtime.
#[derive(Debug, Clone)]
pub enum HostedMutation {
    Bootstrap(v4::BootstrapRuntimeRequest),
    BootstrapPrepared(v4::BootstrapPreparedRuntimeRequest),
    InitializeWorkspace(v4::InitializeWorkspaceRequest),
    RemoveWorkspace(v4::RemoveWorkspaceRequest),
    OpenComplete(v4::OpenAgentCompleteRequest),
    PurgeSlot(v4::PurgeAgentSlotRequest),
    RestoreAndReopen(v4::RestoreAndReopenBatchRequest),
    PrepareResources(v4::PrepareAgentResourcesRequest),
    Restart(v4::RestartAgentRequest),
    Stop(v4::StopAgentRequest),
    InstallSkill(v4::InstallSkillRequest),
    RotateCredential(v4::RotateCredentialRequest),
}

/// Correlated mutation receipts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostedMutationReceipt {
    Bootstrap(v4::BootstrapRuntimeResponse),
    BootstrapPrepared(v4::BootstrapPreparedRuntimeResponse),
    InitializeWorkspace(v4::InitializeWorkspaceResponse),
    RemoveWorkspace(v4::RemoveWorkspaceResponse),
    OpenComplete(v4::OpenAgentCompleteResponse),
    PurgeSlot(v4::PurgeAgentSlotResponse),
    RestoreAndReopen(v4::RestoreAndReopenBatchResponse),
    PrepareResources(v4::PrepareAgentResourcesResponse),
    Restart(v4::RestartAgentResponse),
    Stop(v4::StopAgentResponse),
    InstallSkill(v4::InstallSkillResponse),
    RotateCredential(v4::RotateCredentialResponse),
}

impl HostedMutation {
    // formal: blocked — Project every actual Hosted mutation tag and its exact purge slot into the owner route. | Wire mutation enum projection | Preserve the full twelve-tag projection and the original purge slot. | hosted::provider_endpoint::tests::v4_wire::purge_agent_slot
    pub fn route(&self) -> ProviderMutationRoute<'_> {
        match self {
            HostedMutation::Bootstrap(_) => ProviderMutationRoute::Bootstrap,
            HostedMutation::BootstrapPrepared(_) => ProviderMutationRoute::BootstrapPrepared,
            HostedMutation::InitializeWorkspace(_) => ProviderMutationRoute::InitializeWorkspace,
            HostedMutation::RemoveWorkspace(_) => ProviderMutationRoute::RemoveWorkspace,
            HostedMutation::OpenComplete(_) => ProviderMutationRoute::OpenComplete,
            HostedMutation::PurgeSlot(request) => {
                ProviderMutationRoute::PurgeSlot(request.request.slot.as_str())
            }
            HostedMutation::RestoreAndReopen(_) => ProviderMutationRoute::RestoreAndReopen,
            HostedMutation::PrepareResources(_) => ProviderMutationRoute::PrepareResources,
            HostedMutation::Restart(_) => ProviderMutationRoute::Restart,
            HostedMutation::Stop(_) => ProviderMutationRoute::Stop,
            HostedMutation::InstallSkill(_) => ProviderMutationRoute::InstallSkill,
            HostedMutation::RotateCredential(_) => ProviderMutationRoute::RotateCredential,
        }
    }

    // formal: blocked — Project the exact original control request tag and payload. | Wire ControlRequest and boxed resource payload | Preserve every control variant and exclude direct POST operations. | hosted::provider_endpoint::tests::v4_wire::prepare_agent_resources
    pub fn control_request(&self) -> Option<v4::ControlRequest> {
        Some(match self {
            Self::PrepareResources(request) => {
                v4::ControlRequest::PrepareAgentResources(Box::new(request.clone()))
            }
            Self::Restart(request) => v4::ControlRequest::RestartAgent(request.clone()),
            Self::Stop(request) => v4::ControlRequest::StopAgent(request.clone()),
            Self::InstallSkill(request) => v4::ControlRequest::InstallSkill(request.clone()),
            Self::RotateCredential(request) => {
                v4::ControlRequest::RotateCredential(request.clone())
            }
            _ => return None,
        })
    }

    // formal: blocked — Encode the actual selected Wire payload. | Serde JSON | Use the original operation tag and payload representation. | hosted::provider_endpoint::tests::v4_wire::initialize_workspace
    pub fn encode(&self) -> Result<Vec<u8>, WireValueError> {
        #[derive(serde::Serialize)]
        struct ControlBody<T> {
            t: &'static str,
            d: T,
        }
        match self {
            Self::Bootstrap(request) => serde_json::to_vec(request),
            Self::BootstrapPrepared(request) => serde_json::to_vec(request),
            Self::InitializeWorkspace(request) => serde_json::to_vec(request),
            Self::RemoveWorkspace(request) => serde_json::to_vec(request),
            Self::OpenComplete(request) => serde_json::to_vec(request),
            Self::PurgeSlot(request) => serde_json::to_vec(request),
            Self::RestoreAndReopen(request) => serde_json::to_vec(request),
            Self::PrepareResources(request) => serde_json::to_vec(&ControlBody {
                t: "prepare_agent_resources_v4",
                d: request,
            }),
            Self::Restart(request) => serde_json::to_vec(&ControlBody {
                t: "restart_agent",
                d: request,
            }),
            Self::Stop(request) => serde_json::to_vec(&ControlBody {
                t: "stop_agent",
                d: request,
            }),
            Self::InstallSkill(request) => serde_json::to_vec(&ControlBody {
                t: "install_skill",
                d: request,
            }),
            Self::RotateCredential(request) => serde_json::to_vec(&ControlBody {
                t: "rotate_credential",
                d: request,
            }),
        }
        .map_err(|_| WireValueError::Rejected("runtime v4 request could not be encoded".into()))
    }

    // formal: blocked — Read the exact original fence, operation ID and provenance. | Wire fenced request projection | Carry the original fields from each concrete Wire variant. | hosted::provider_endpoint::tests::v4_wire::open_agent_complete
    pub fn authority(&self) -> (u64, &str, Option<&v4::MutationProvenance>) {
        // formal: no decision — Borrow the original request fields in order.
        fn fields<'a, T>(
            request: &'a FencedRequest<T>,
            id: &'a str,
        ) -> (u64, &'a str, Option<&'a v4::MutationProvenance>) {
            (request.authority_fence, id, request.provenance.as_ref())
        }
        match self {
            Self::Bootstrap(request) => fields(request, &request.request.rt_op_id),
            Self::BootstrapPrepared(request) => fields(request, &request.request.rt_op_id),
            Self::InitializeWorkspace(request) => fields(request, &request.request.rt_op_id),
            Self::RemoveWorkspace(request) => fields(request, &request.request.rt_op_id),
            Self::OpenComplete(request) => fields(request, &request.request.rt_op_id),
            Self::PurgeSlot(request) => fields(request, &request.request.rt_op_id),
            Self::RestoreAndReopen(request) => fields(request, &request.request.rt_op_id),
            Self::PrepareResources(request) => fields(request, &request.request.rt_op_id),
            Self::Restart(request) => fields(request, &request.request.rt_op_id),
            Self::Stop(request) => fields(request, &request.request.rt_op_id),
            Self::InstallSkill(request) => fields(request, &request.request.rt_op_id),
            Self::RotateCredential(request) => fields(request, &request.request.rt_op_id),
        }
    }

    // formal: blocked — Read the Agent slot of the original mutation. | Wire fenced request projection | Project the exact per-Agent payload and preserve None for unscoped mutations. | hosted::provider_endpoint::tests::v4_wire::open_agent_complete
    pub fn slot(&self) -> Option<&AgentSlot> {
        match self {
            Self::OpenComplete(request) => Some(&request.request.resources.agent_id),
            Self::PurgeSlot(request) => Some(&request.request.slot),
            Self::PrepareResources(request) => Some(&request.request.resources.agent_id),
            Self::Restart(request) => Some(&request.request.agent.agent_id),
            Self::Stop(request) => Some(&request.request.slot),
            Self::InstallSkill(request) => Some(&request.request.install.agent_id),
            _ => None,
        }
    }
}

impl From<v4::ControlResponse> for HostedMutationReceipt {
    // formal: blocked — Preserve the exact typed control response. | Wire ControlResponse projection | Return the original typed receipt and authority fence. | hosted::provider_endpoint::tests::v4_wire::open_agent_complete
    fn from(response: v4::ControlResponse) -> Self {
        match response {
            v4::ControlResponse::PrepareAgentResources(receipt) => Self::PrepareResources(receipt),
            v4::ControlResponse::RestartAgent(receipt) => Self::Restart(receipt),
            v4::ControlResponse::StopAgent(receipt) => Self::Stop(receipt),
            v4::ControlResponse::InstallSkill(receipt) => Self::InstallSkill(receipt),
            v4::ControlResponse::RotateCredential(receipt) => Self::RotateCredential(receipt),
        }
    }
}

#[path = "hosted_control_transport/attachment_ready.rs"]
pub mod attachment_ready;
#[path = "hosted_control_transport/attachment_ready_policy.rs"]
pub mod attachment_ready_policy;
