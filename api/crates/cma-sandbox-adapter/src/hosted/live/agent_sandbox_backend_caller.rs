use super::{HostedAgentOpenSettings, HostedBackend, HostedControlTransport};
use cma_sandbox_contract::binding_diagnostics::{adapter as timed, Stage};
use cma_sandbox_contract::ingress_budget::{
    AdmissionRefusal, AdmittedError, AdmittedOperation, IngressOwnershipPolicy, OwnedWork,
};
use crate::{
    agent_sandbox::native::AgentSandboxClient,
    provider::ProviderSandboxRequest,
    AdapterError, HomeVolumeAttachment, Result, RuntimeHandle,
};
use cma_runtime_wire::{
    agent_filesystem::{AgentFileReadReceipt, AgentFileReadRequest},
    runtime_status::{RuntimeStatus, RuntimeStatusRequest},
    wire::{self, RequestFrame, ResponseFrame},
    AgentSlot,
};
use cma_sandbox_contract::{
    conversation_channel::ConversationChannel,
    conversation_output::ConversationUpdate,
    provider_finality::{RuntimeFinalityReceipt, RuntimeProvisionReceipt},
    runtime::{RuntimeLifecycle, RuntimeTransitionAction},
    runtime_retirement::RetirementPod,
};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};
use std::sync::Arc;
use tokio::sync::mpsc;

type RuntimeInspection = cma_sandbox_contract::runtime::RuntimeInspection<RuntimeHandle, RuntimeStatus>;
type RuntimeObservation = cma_sandbox_contract::runtime::RuntimeObservation<RuntimeHandle>;
type RuntimeTransitionPermit = cma_sandbox_contract::runtime::RuntimeTransitionPermit<RuntimeHandle>;

pub struct AgentSandboxBackend {
    client: AgentSandboxClient,
    transport: Arc<dyn HostedControlTransport>,
    startup_breaker: startup_breaker::StartupBreaker,
    assignments:
        std::sync::Mutex<std::collections::BTreeMap<RuntimeHandle, Arc<binding::Assignment>>>,
    single_exchange_file_reads: bool,
}

#[path = "agent_sandbox_startup_breaker_caller.rs"]
mod startup_breaker;

#[path = "agent_sandbox_binding_caller.rs"]
mod binding;
#[path = "agent_sandbox_context_caller.rs"]
mod context;
#[path = "agent_sandbox_file_read_caller.rs"]
mod file_read;
#[path = "agent_sandbox_retirement_caller.rs"]
mod retirement;
#[path = "agent_sandbox_status_caller.rs"]
mod status;
use context::observation;
pub use context::NativeRuntimeHydration;
pub use context::NativeStatusInspection;

crate::native_hosted_backend! {
    fn stale_turn_producer(
        &self,
        _: &RuntimeHandle,
    ) -> Option<&dyn crate::stale_turn::StaleTurnProducer> {
        self.transport.stale_turn_producer()
    }

    // formal: core — Compute assignment headroom from the actual locked cache length and its original limit. | hosted::runtime_route_policy::native_assignment_headroom
    fn startup_binding_headroom(&self, _handles: &[RuntimeHandle]) -> Option<usize> {
        Some(crate::runtime_route_policy::native_assignment_headroom(
            binding::MAX_ASSIGNMENTS,
            self.assignments.lock().unwrap().len(),
        ))
    }
    async fn read_sandbox_owner_watermark(
        &self,
        handle: &RuntimeHandle,
        receiver: &cma_runtime_wire::wire::v4::RuntimeIdentity,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
        self.transport.read_sandbox_owner_watermark(handle, receiver).await
    }

    async fn prepare_revive_receiver(
        &self,
        handle: &RuntimeHandle,
        receiver: &cma_runtime_wire::wire::v4::RuntimeIdentity,
    ) -> crate::Result<Option<Box<dyn cma_sandbox_contract::revive_receiver::PreparedReviveScope>>> {
        self.transport.prepare_revive_receiver(handle, receiver).await
    }

    async fn challenge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        owner: &crate::owner_protocol::SandboxTransportOwner,
        startup_receiver: bool,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerChallenge> {
        self.transport.challenge_sandbox_owner(handle, owner, startup_receiver).await
    }

    async fn confirm_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        confirmation: &crate::owner_protocol::SandboxOwnerConfirmation,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerAcknowledgement> {
        self.transport.confirm_sandbox_owner(handle, confirmation).await
    }

    fn desktop_ownership(
        &self,
        _: &RuntimeHandle,
    ) -> Option<&dyn crate::desktop_ownership::DesktopOwnedRuntime> {
        self.transport.desktop_ownership()
    }
    fn capacity_recovery_transport(
        &self,
        _handle: &RuntimeHandle,
    ) -> Option<&dyn super::CapacityRecoveryNativeTransport> {
        Some(self)
    }

    async fn hydrate_retained_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        boot_id: Option<&str>,
    ) -> Result<crate::hosted::live::NativeRuntimeHydration> {
        self.hydrate_native_runtime(handle, request, home, boot_id).await
    }

    async fn publish_retained_runtime(
        &self,
        handle: &RuntimeHandle,
        home: &HomeVolumeAttachment,
        hydration: &crate::hosted::live::NativeRuntimeHydration,
        authority: &dyn crate::RetainedRuntimeAuthority,
        publish: &mut (dyn FnMut() + Send),
    ) -> Result<()> {
        let (proof, policy) = tokio::join!(
            self.client.native_runtime_proof(handle, &hydration.request, home),
            self.client.verify_native_runtime_policy(handle, home),
        );
        let proof = proof?;
        self.client.complete_native_runtime_policy(home, proof.member(), policy)?;
        if proof.pod() != &hydration.pod
            || !proof.matches(&hydration.request, home)?
            || !observation(proof.member())?.lifecycle.is_running()
        {
            return Err(AdapterError::Rejected("bound Sandbox changed before publication".into()));
        }
        authority.revalidate().await?;
        if self.client.pod_binding(handle).await? != hydration.pod {
            return Err(AdapterError::Rejected("bound Sandbox Pod changed before publication".into()));
        }
        let identity = crate::hosted::deployment_bridge::provider_request_identity(&hydration.request)?;
        let digest = crate::provider_request_digest(&hydration.request)?;
        self.transport.publish_native_runtime(handle, &identity.sandbox_id, &digest, &mut || {
            if hydration.boot_verified {
                self.publish_verified_assignment(handle, hydration, home)?;
            }
            publish();
            Ok(())
        }).await
    }

    async fn read_file_with_binding(
        &self,
        handle: &RuntimeHandle,
        home: &HomeVolumeAttachment,
        request: &AgentFileReadRequest,
    ) -> Result<Option<AgentFileReadReceipt>> {
        self.read_bound_file(handle, home, request).await
    }

    async fn open_desktop(&self, handle: &RuntimeHandle) -> Result<crate::DesktopConnectionHandle> {
        self.transport.open_desktop(handle).await
    }

    fn native_pools(&self) -> Option<&dyn crate::agent_sandbox::native::NativePoolControl> {
        Some(self.client.warm_pools())
    }
    async fn select_native_pool(
        &self,
        request: &ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<crate::agent_sandbox::native::NativePoolBinding>> {
        self.client
            .warm_pools()
            .select_runtime(request, image, home)
            .await
    }
    async fn select_native_canary_pool(
        &self,
        request: &ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::agent_sandbox::native::NativePoolBinding> {
        self.client
            .warm_pools()
            .select_runtime_with_cold_policy(request, image, home, true)
            .await?
            .ok_or_else(|| crate::AdapterError::Rejected("native canary pool unavailable".into()))
    }

    async fn validate_funding(
        &self,
        request: &ProviderSandboxRequest,
        _existing: Option<&RuntimeHandle>,
    ) -> Result<()> {
        if let Some(until) = request.funded_until {
            crate::agent_sandbox::native::funding::deadline(until)?;
        }
        Ok(())
    }
    async fn set_runtime_deadline(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        until: u64,
    ) -> Result<()> {
        self.client
            .set_runtime_deadline(handle, request, until)
            .await
    }
    async fn provision(&self, request: ProviderSandboxRequest) -> Result<RuntimeHandle> {
        let mut timing = crate::agent_sandbox::provision_timing::ProvisionTiming::new();
        let (handle, request) = match self.client.provision_native_pool(&request).await? {
            Some(admitted) => admitted,
            None => (self.client.create(&request).await?, request),
        };
        timing.completed("runtime_admission");
        self.bind(&handle, &request).await?;
        timing.completed("runtime_binding");
        Ok(handle)
    }
    async fn provision_with_home(
        &self,
        request: ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<RuntimeHandle> {
        if !home.request.policy.is_native_vct() {
            return self.provision(request).await;
        }
        let mut timing = crate::agent_sandbox::provision_timing::ProvisionTiming::new();
        let (handle, request) = self
            .client
            .provision_native_pool_with_home(request, home)
            .await?;
        timing.completed("runtime_admission");
        self.bind(&handle, &request).await?;
        timing.completed("runtime_binding");
        Ok(handle)
    }
    async fn probe_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        owner: &crate::owner_protocol::TransportOwner,
    ) -> Result<cma_sandbox_contract::runtime_retirement::RetirementReceiverProbe> {
        self.transport
            .probe_retirement_receiver(handle, request, home, owner, None)
            .await
    }
    async fn challenge_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        receiver: &cma_sandbox_contract::runtime_retirement::RetirementReceiver,
    ) -> Result<bool> {
        self.challenge_receiver(handle, request, home, receiver)
            .await
    }
    async fn retire_verified(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        receiver: Option<&RetirementPod>,
    ) -> Result<()> {
        self.retire_with_proof(handle, request, home, receiver)
            .await
    }
    async fn verify_retired(
        &self,
        handle: &RuntimeHandle,
        home: &HomeVolumeAttachment,
    ) -> Result<()> {
        self.client.verify_retired(handle, home).await
    }
    async fn teardown_retained(&self, handle: &RuntimeHandle) -> Result<()> {
        self.teardown(handle).await
    }
    async fn suspend(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<()> {
        self.forget_assignment(handle);
        self.client.suspend(handle, request).await?;
        self.transport.retire(handle).await
    }
    async fn verify_suspended(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        for_retirement: bool,
    ) -> Result<()> {
        if for_retirement {
            return self
                .client
                .verify_retirement_suspension(handle, request)
                .await;
        }
        self.client.verify_suspended(handle, request).await
    }
    fn retained_startup_policy(&self) -> Option<&dyn super::HostedRetainedStartupPolicy> {
        Some(self)
    }
    async fn resume(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
    ) -> Result<()> {
        self.client.resume(handle, previous, next).await?;
        self.finish_resume(handle, next, binding::Readiness::Revive).await
    }
    async fn resume_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<()> {
        self.client
            .resume_with_home(handle, previous, next, home)
            .await?;
        self.finish_resume(handle, next, binding::Readiness::Revive).await
    }
    async fn upgrade_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<()> {
        self.client
            .upgrade_with_home(handle, previous, next, home)
            .await?;
        self.finish_resume(handle, next, binding::Readiness::Standard).await
    }
    async fn provision_receipted(
        &self,
        request: ProviderSandboxRequest,
        operation_id: &str,
        request_sha256: &str,
    ) -> Result<RuntimeProvisionReceipt> {
        let receipt = self
            .client
            .create_receipted(&request, operation_id, request_sha256)
            .await?;
        self.bind(receipt.handle(), &request).await?;
        Ok(receipt)
    }
    async fn supports_journaled_create(&self, _request: &ProviderSandboxRequest) -> Result<bool> {
        Ok(true)
    }
    async fn finalize_create_allocation(
        &self,
        rollback: &crate::create_allocation::CreateAllocationRollback,
        journal: &dyn crate::create_allocation::AllocationRollbackJournal,
    ) -> Result<Option<crate::create_allocation::CreateAllocationFinality>> {
        let result = self.client.finalize_create_allocation(rollback, journal).await?;
        if let (Some(handle), Some(_)) = (&rollback.original_runtime, result.as_ref()) {
            self.forget_assignment(handle);
            self.transport.retire(handle).await?;
        }
        Ok(result)
    }
    async fn finalize_runtime(
        &self,
        original: &RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> Result<RuntimeFinalityReceipt> {
        self.forget_assignment(original.handle());
        self.transport.retire(original.handle()).await?;
        self.client.finalize(original, operation_id).await
    }
    async fn runtime_termination(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<cma_sandbox_contract::runtime::RuntimeTermination>> {
        self.client.runtime_termination(handle).await
    }

    async fn runtime_exists_for_sandbox(&self, sandbox_id: &str) -> Result<bool> {
        Ok(self
            .inventory()
            .await?
            .iter()
            .any(|runtime| runtime.sandbox_id == sandbox_id))
    }

    async fn inventory(&self) -> Result<Vec<RuntimeObservation>> {
        self.client
            .inventory()
            .await?
            .iter()
            .map(observation)
            .collect()
    }
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<RuntimeObservation>> {
        self.adopt_unattached(handle, request).await
    }
    async fn adopt_with_home(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<Option<RuntimeObservation>> {
        if !home.request.policy.is_native_vct() {
            return self.adopt(handle, request).await;
        }
        self.adopt_persisted_home(handle, request, home).await
    }
    async fn inspect_native_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<Option<RuntimeInspection>> {
        self.inspect_native_context(handle, request, home).await
    }
    async fn inspect_native_runtime_after(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        admission: &cma_sandbox_contract::inspection_admission::InspectionAdmission,
    ) -> Result<Option<RuntimeInspection>> {
        self.inspect_native_context_after(handle, request, home, admission)
            .await
    }

    async fn inspect_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<Option<super::NonexecutingRuntimeProof>> {
        self.startup_breaker.reset(handle);
        self.client
            .inspect_nonexecuting_runtime(handle, request, home)
            .await
    }

    async fn suspend_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        proof: &super::NonexecutingRuntimeProof,
    ) -> Result<()> {
        self.startup_breaker.reset(handle);
        self.client
            .suspend_nonexecuting_runtime(handle, request, home, proof)
            .await
    }

    async fn run_recovery_command(
        &self,
        handle: &RuntimeHandle,
        command: &super::RuntimeRecoveryCommand,
    ) -> Result<Vec<u8>> {
        self.client.run_recovery_command(handle, command).await
    }

    async fn reclaim(&self, expected: &RuntimeObservation) -> Result<()> {
        let Some(object) = self.client.get(&expected.handle).await? else {
            return Ok(());
        };
        if observation(&object)? != *expected {
            return Err(AdapterError::Rejected(
                "Sandbox changed before reclamation".into(),
            ));
        }
        self.teardown(&expected.handle).await
    }
    async fn read_open_agent_notice(
        &self,
        handle: &RuntimeHandle,
        request: &cma_runtime_wire::wire::v4::ReadOpenAgentNoticeRequest,
    ) -> crate::Result<cma_runtime_wire::wire::v4::ReadOpenAgentNoticeResponse> {
        self.transport.read_open_agent_notice(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &crate::hosted_control_values::HostedMutation,
    ) -> crate::Result<crate::hosted_control_values::HostedMutationReceipt> {
        self.transport.exchange_mutation(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame> {
        self.exchange_frame(handle, request).await
    }
    fn exchange_admitted<'a>(
        &'a self,
        handle: &'a RuntimeHandle,
        request: OwnedWork<RequestFrame>,
        policy: &IngressOwnershipPolicy,
    ) -> std::result::Result<AdmittedOperation<'a, ResponseFrame>, AdmittedError> {
        self.exchange_admitted_frame(handle, request, policy)
    }
    async fn export_agent_history(
        &self,
        handle: &RuntimeHandle,
        agent: &AgentSlot,
    ) -> Result<Vec<u8>> {
        self.transport.export_agent_history(handle, agent).await
    }
    #[allow(clippy::too_many_arguments)]
    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &cma_runtime_wire::AgentSlot,
        authority_fence: u64,
        conversation_id: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::Result<ConversationChannel> {
        self.transport
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation_id,
                cwd,
                settings,
                updates,
            )
            .await
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> Result<()> {
        self.forget_assignment(handle);
        self.transport.retire(handle).await?;
        self.client.delete(handle).await
    }
}

#[path = "agent_sandbox_backend_capacity_recovery_caller.rs"]
mod capacity_recovery;

#[path = "runtime_routing_binding.rs"]
mod routing;
pub use routing::{RuntimeBackends, RuntimeRoutingStore};

#[cfg(test)]
#[path = "runtime_history_tests.rs"]
mod history_tests;

#[cfg(test)]
#[path = "runtime_routing_tests.rs"]
mod routing_tests;

#[cfg(test)]
#[path = "agent_sandbox_backend_ingress_tests.rs"]
mod ingress_tests;

#[path = "retained_startup_policy_native_binding.rs"]
mod retained_policy;
