use super::HostedAgentOpenSettings;
use crate::ingress_budget::{AdmittedError, AdmittedOperation, IngressOwnershipPolicy, OwnedWork};
use crate::wire::{RequestFrame, ResponseFrame};
use crate::{AdapterError, ConversationChannel, ConversationUpdate, RuntimeHandle};
use tokio::sync::mpsc;

pub use crate::hosted_control_values::{
    with_hosted_attachment_identity, HostedAttachmentIdentity, HostedMutation, HostedMutationReceipt,
};
pub(super) use crate::hosted_control_values::{
    current_attachment_identity, current_mutation_home, observe_attachment_stream,
    pin_attachment_stream, with_mutation_home,
};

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
        _binding: &crate::agent_sandbox::native::PodBinding,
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
        _: &crate::agent_sandbox::native::PodBinding,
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
        _pod: &crate::agent_sandbox::native::PodBinding,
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

#[path = "attachment_ready_caller.rs"]
mod attachment_ready;
pub(super) use attachment_ready::validate_attachment_ready;
#[cfg(test)]
pub(super) use attachment_ready::validated_retained_boundary;
