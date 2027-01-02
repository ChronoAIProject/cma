use super::HostedAgentOpenSettings;
use crate::ingress_budget::{AdmittedError, AdmittedOperation, IngressOwnershipPolicy, OwnedWork};
use crate::wire::v4;
use crate::wire::{FencedRequest, RequestFrame, ResponseFrame};
use crate::{AdapterError, ConversationChannel, ConversationUpdate, RuntimeHandle};
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;

/// Identity from the accepted mutation receipt for one retained conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostedAttachmentIdentity {
    pub runtime: RuntimeHandle,
    pub slot: crate::AgentSlot,
    pub authority_fence: u64,
    pub boot_id: String,
    pub rt_op_id: String,
    pub conversation_id: crate::ConversationId,
    pub stream_id: Option<uuid::Uuid>,
}

struct AttachmentContext {
    identity: HostedAttachmentIdentity,
    observed_stream: Option<Arc<OnceLock<uuid::Uuid>>>,
}

tokio::task_local! {
    static ATTACHMENT_CONTEXT: AttachmentContext;
    static RETAINED_CONTROL_OUTPUT: Option<Arc<RetainedControlCheck>>;
    static MUTATION_HOME: (RuntimeHandle, String);
}

pub(in crate::hosted) async fn with_mutation_home<F: std::future::Future>(
    handle: &RuntimeHandle,
    home_directory: &str,
    mutation: F,
) -> F::Output {
    MUTATION_HOME
        .scope((handle.clone(), home_directory.to_owned()), mutation)
        .await
}

pub(super) fn current_mutation_home(handle: &RuntimeHandle) -> Option<String> {
    MUTATION_HOME
        .try_with(|(target, home)| (target == handle).then(|| home.clone()))
        .ok()
        .flatten()
}

/// Carry accepted receipt identity through the hosted backend to the WebSocket.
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

pub(super) async fn observe_attachment_stream<F: std::future::Future>(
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

/// Durable output position for a same-prompt control handoff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RetainedControlOutput {
    Uncommitted { stream_id: Option<String> },
    Committed(crate::RuntimeOutputSource),
}

/// Read the durable position again once the Runtime's Ready evidence is known.
type ReadControlOutput = dyn Fn() -> std::pin::Pin<
        Box<dyn std::future::Future<Output = crate::Result<RetainedControlOutput>> + Send>,
    > + Send
    + Sync;

pub struct RetainedControlCheck {
    initial: RetainedControlOutput,
    approval: Option<String>,
    read_current: Box<ReadControlOutput>,
}

impl RetainedControlCheck {
    // formal: no decision — Keep the initial checkpoint, pending approval and fresh-read callback together.
    pub fn new<F, R>(
        initial: RetainedControlOutput,
        approval: Option<String>,
        read_current: F,
    ) -> Self
    where
        F: Fn() -> R + Send + Sync + 'static,
        R: std::future::Future<Output = crate::Result<RetainedControlOutput>> + Send + 'static,
    {
        Self {
            initial,
            approval,
            read_current: Box::new(move || Box::pin(read_current())),
        }
    }
}

// formal: blocked — Astra, task-local lifetime. Carry the original cursor and its readback for this verified Runtime attach. | hosted::hosted_control_transport::attachment_ready::tests::retained_control_output_must_cover_the_committed_cursor
pub async fn with_retained_control_output<F: std::future::Future>(
    check: Option<Arc<RetainedControlCheck>>,
    attach: F,
) -> F::Output {
    RETAINED_CONTROL_OUTPUT.scope(check, attach).await
}

impl RetainedControlOutput {
    // formal: blocked — Forward the original output variant and its borrowed coordinates to retained_output_position. | Cross-crate Adapter decision | Retain both stream shapes and the original committed position. | hosted::hosted_control_transport::attachment_ready::tests::retained_control_output_position_preserves_exact_coordinates
    pub fn position(&self) -> (Option<&str>, u64, Option<&str>) {
        use cma_sandbox_adapter::hosted_observation::{
            retained_output_position, RetainedOutputObservation,
        };

        let observed = match self {
            Self::Uncommitted { stream_id } => {
                RetainedOutputObservation::Uncommitted(stream_id.as_deref())
            }
            Self::Committed(output) => RetainedOutputObservation::Committed(
                output.stream_id.as_str(),
                output.cursor,
                output.payload_sha256.as_str(),
            ),
        };
        retained_output_position(observed)
    }
}

// formal: blocked — Astra, fresh checkpoint read. Recheck the stable command after the native Ready and apply the journal contract to both durable snapshots. | hosted::hosted_control_transport::attachment_ready::tests::retained_control_output_must_cover_the_committed_cursor
pub(super) async fn check_retained_control_output(
    boundary: &crate::agent_capacity_recovery::RetainedOutputBoundary,
    acknowledged_digest: Option<&str>,
    native_approval: Option<Option<&str>>,
) -> crate::Result<()> {
    use super::retained_output_identity::{
        retained_control_approval_matches, retained_control_output_covers,
    };
    let Some(check) = RETAINED_CONTROL_OUTPUT
        .try_with(Clone::clone)
        .ok()
        .flatten()
    else {
        return Ok(());
    };
    if let Some(native_approval) = native_approval {
        if !retained_control_approval_matches(check.approval.as_deref(), native_approval) {
            return Err(AdapterError::OperationIdentityConflict(
                "retained Runtime approval changed while reopening input".into(),
            ));
        }
    }
    let current = (check.read_current)().await?;
    if !retained_control_output_covers(
        check.initial.position(),
        current.position(),
        &boundary.stream_id,
        boundary.acknowledged_through,
        boundary.observed_through,
        acknowledged_digest,
    ) {
        return Err(AdapterError::OperationIdentityConflict(
            "retained Runtime output changed while reopening input".into(),
        ));
    }
    Ok(())
}

pub(super) fn current_attachment_identity() -> Option<HostedAttachmentIdentity> {
    ATTACHMENT_CONTEXT
        .try_with(|context| context.identity.clone())
        .ok()
}

fn pin_attachment_stream(stream: uuid::Uuid) -> crate::Result<()> {
    ATTACHMENT_CONTEXT.with(|context| {
        if let Some(observed) = &context.observed_stream {
            if *observed.get_or_init(|| stream) != stream {
                return Err(AdapterError::Rejected(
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
    pub(super) fn control_request(&self) -> Option<v4::ControlRequest> {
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

    pub(super) fn encode(&self) -> crate::Result<Vec<u8>> {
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
        .map_err(|_| AdapterError::Rejected("runtime v4 request could not be encoded".into()))
    }

    pub(super) fn authority(&self) -> (u64, &str, Option<&v4::MutationProvenance>) {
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

    pub(super) fn slot(&self) -> Option<&crate::AgentSlot> {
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

/// Runtime control-link implementation paired with the provider lifecycle.
#[async_trait::async_trait]
pub trait HostedControlTransport: Send + Sync {
    async fn read_sandbox_owner_watermark(
        &self,
        _handle: &RuntimeHandle,
        _receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
        Err(crate::AdapterError::Unsupported(
            "Sandbox ownership watermark is unavailable".into(),
        ))
    }

    async fn prepare_revive_receiver(
        &self,
        _handle: &RuntimeHandle,
        _receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<Option<Box<dyn crate::PreparedReviveScope>>> {
        Ok(None)
    }

    async fn challenge_sandbox_owner(
        &self,
        _handle: &RuntimeHandle,
        _owner: &crate::owner_protocol::SandboxTransportOwner,
        _startup_receiver: bool,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerChallenge> {
        Err(crate::AdapterError::Unsupported(
            "Sandbox ownership exchange is unavailable".into(),
        ))
    }

    async fn confirm_sandbox_owner(
        &self,
        _handle: &RuntimeHandle,
        _confirmation: &crate::owner_protocol::SandboxOwnerConfirmation,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerAcknowledgement> {
        Err(crate::AdapterError::Unsupported(
            "Sandbox ownership exchange is unavailable".into(),
        ))
    }

    async fn probe_retirement_receiver(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::provider::ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
        _owner: &crate::owner_protocol::TransportOwner,
        _expected_uid: Option<&str>,
    ) -> crate::Result<crate::RetirementReceiverProbe> {
        Ok(crate::RetirementReceiverProbe::Inconclusive)
    }

    fn stale_turn_producer(&self) -> Option<&dyn crate::stale_turn::StaleTurnProducer> {
        None
    }

    async fn challenge_retirement_receiver(
        &self,
        _handle: &RuntimeHandle,
        _binding: &crate::agent_sandbox::PodBinding,
        _owner: &crate::owner_protocol::TransportOwner,
    ) -> crate::Result<bool> {
        Err(crate::AdapterError::Unsupported(
            "native retirement challenge is unavailable".into(),
        ))
    }

    fn desktop_ownership(&self) -> Option<&dyn crate::desktop_ownership::DesktopOwnedRuntime> {
        None
    }
    async fn open_desktop(
        &self,
        _handle: &RuntimeHandle,
    ) -> crate::Result<crate::DesktopConnectionHandle> {
        Err(crate::AdapterError::Unsupported(
            "runtime desktop is unavailable".into(),
        ))
    }

    /// Optional native status exchange whose fresh proof is made after checkout.
    /// None retains the original backend inspection and transport behavior.
    async fn inspect_native_status(
        &self,
        _inspection: &super::NativeStatusInspection<'_>,
    ) -> crate::Result<Option<crate::RuntimeInspection>> {
        Ok(None)
    }

    async fn verify_retained_startup_policy(
        &self,
        _handle: &RuntimeHandle,
        _readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> crate::Result<crate::RuntimeStartupPolicyObservation> {
        Err(crate::AdapterError::Unsupported(
            "retained startup policy readback is unavailable".into(),
        ))
    }

    async fn bind_runtime(&self, _handle: &RuntimeHandle, _sandbox_id: &str) -> crate::Result<()> {
        Ok(())
    }

    /// Exact acknowledged native assignment identity for transport reuse.
    async fn bind_native_runtime(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        _request_sha256: &str,
    ) -> crate::Result<()> {
        self.bind_runtime(handle, sandbox_id).await
    }

    async fn prove_native_runtime_boot(
        &self,
        _: &RuntimeHandle,
        _: &crate::agent_sandbox::PodBinding,
        _: &str,
        _: &crate::RuntimeStatusRequest,
        _: &str,
    ) -> crate::Result<()> {
        Err(crate::AdapterError::Unsupported(
            "retained runtime boot proof is unavailable".into(),
        ))
    }

    async fn publish_native_runtime(
        &self,
        _: &RuntimeHandle,
        _: &str,
        _: &str,
        _: &mut (dyn FnMut() -> crate::Result<()> + Send),
    ) -> crate::Result<()> {
        Err(crate::AdapterError::Unsupported(
            "native runtime publication is unavailable".into(),
        ))
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> crate::Result<ResponseFrame>;

    async fn read_open_agent_notice(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::wire::v4::ReadOpenAgentNoticeRequest,
    ) -> crate::Result<crate::wire::v4::ReadOpenAgentNoticeResponse> {
        Err(crate::AdapterError::Unsupported(
            "pre-Ready Open notices are unavailable".into(),
        ))
    }

    async fn exchange_mutation(
        &self,
        _handle: &RuntimeHandle,
        _request: &HostedMutation,
    ) -> crate::Result<HostedMutationReceipt> {
        Err(AdapterError::Unsupported(
            "fenced runtime mutations are unavailable".into(),
        ))
    }

    /// Dispatch a checked read only to the observed native Pod and assignment.
    async fn exchange_bound_file_read(
        &self,
        _handle: &RuntimeHandle,
        _pod: &crate::agent_sandbox::PodBinding,
        _request_sha256: &str,
        _request: crate::AgentFileReadRequest,
    ) -> crate::Result<Option<ResponseFrame>> {
        Ok(None)
    }

    /// Admit transport, decode and result storage before constructing work.
    /// The default refuses without boxing or invoking the legacy exchange.
    fn exchange_admitted<'a>(
        &'a self,
        _handle: &'a RuntimeHandle,
        _request: OwnedWork<RequestFrame>,
        _policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, ResponseFrame>, AdmittedError> {
        Err(AdmittedError::Unsupported(
            "control transport has no admitted exchange implementation",
        ))
    }

    async fn export_agent_history(
        &self,
        _handle: &RuntimeHandle,
        _agent: &crate::AgentSlot,
    ) -> crate::Result<Vec<u8>> {
        Err(AdapterError::Unsupported(
            "agent history export is not supported".into(),
        ))
    }

    /// Attach an existing native conversation for capacity recovery. This is
    /// separate from ordinary attachment so a runtime cannot replay input or
    /// infer native state from a durable active-turn field.
    async fn reattach_existing_capacity_recovery(
        &self,
        _request: &crate::agent_capacity_recovery::CapacityRecoveryRequest,
        _updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<
        (
            ConversationChannel,
            crate::agent_capacity_recovery::CapacityRecoveryConfirmation,
        ),
        crate::agent_capacity_recovery::CapacityRecoveryError,
    > {
        Err(crate::agent_capacity_recovery::CapacityRecoveryError::Unsupported)
    }

    /// Attach to the exact previously opened conversation without starting a process.
    #[allow(clippy::too_many_arguments)]
    async fn attach_agent(
        &self,
        _handle: &RuntimeHandle,
        _slot: &crate::AgentSlot,
        _authority_fence: u64,
        _conversation_id: &str,
        _cwd: &str,
        _settings: HostedAgentOpenSettings,
        _updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::Result<ConversationChannel> {
        Err(crate::AdapterError::Unsupported(
            "conversation attachment is unavailable".into(),
        ))
    }

    async fn retire(&self, handle: &RuntimeHandle) -> crate::Result<()>;

    /// Evict idle cached local transport sessions for `handle` without touching
    /// bindings, active attachments, or remote runtime state.
    async fn release_idle_transport(&self, _handle: &RuntimeHandle) {}
}

#[path = "hosted_control_transport/attachment_ready.rs"]
mod attachment_ready;
pub(super) use attachment_ready::validate_attachment_ready;
#[cfg(test)]
pub(super) use attachment_ready::validated_retained_boundary;
