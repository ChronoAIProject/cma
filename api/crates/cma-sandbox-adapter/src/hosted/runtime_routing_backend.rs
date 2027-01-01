//! Preserve each runtime and home provider through creation and recovery.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_runtime_routing_binding {
    () => {
use super::*;
use cma_sandbox_adapter::runtime_routing_backend_ingress::{admitted_runtime_route, AdmittedRuntimeRoute};
use crate::ingress_budget::{AdmissionRefusal, AdmittedError, AdmittedOperation, IngressOwnershipPolicy, OwnedWork};
#[path = "runtime_routing_provider_binding.rs"]
mod provider;
#[path = "runtime_routing_selection_binding.rs"]
mod selection;
pub use self::provider::RuntimeRoutingStore;
/// New allocations use the selected provider. Existing runtime handles retain
/// their provider during rollout and rollback; inventory includes both owners.
pub struct RuntimeBackends {
    pub agent_sandbox: Option<Arc<dyn HostedBackend>>,
    pub opensandbox: Option<Arc<dyn HostedBackend>>,
    pub allocate_agent_sandbox: bool,
    pub routing: Arc<dyn RuntimeRoutingStore>,
    pub home_routes: Option<Arc<crate::RoutedHomeVolumes>>,
}
impl RuntimeBackends {
    // formal: blocked — Look up the configured backend selected by the recorded route. | Cross-crate Adapter and HostedBackend trait objects | Call hosted::runtime_routing_backend_ingress::admitted_runtime_route on the actual ownership and handle. | b6_ingress_router_missing_provider_refuses_without_allocation_or_failover
    fn admitted_backend<T>(
        &self,
        handle: &RuntimeHandle,
        request: &OwnedWork<T>,
        policy: &IngressOwnershipPolicy,
    ) -> std::result::Result<&dyn HostedBackend, AdmittedError> {
        let backend = match admitted_runtime_route(request.belongs_to(policy), handle.0.as_bytes()) {
            AdmittedRuntimeRoute::ForeignOwnership => {
                return Err(AdmissionRefusal::InvalidPlan {
                    phase: "routed request ownership",
                }
                .into());
            }
            AdmittedRuntimeRoute::AgentSandbox => &self.agent_sandbox,
            AdmittedRuntimeRoute::OpenSandbox => &self.opensandbox,
        };
        backend.as_deref().ok_or(AdmittedError::Unavailable(
            "recorded runtime provider is not configured",
        ))
    }
}

super::super::adapter::routing_hosted_backend! {
    fn startup_binding_headroom(&self, handles: &[RuntimeHandle]) -> Option<usize> {
        self.batch_startup_binding_headroom(handles)
    }
    async fn read_sandbox_owner_watermark(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
        self.for_handle(handle)?.read_sandbox_owner_watermark(handle, receiver).await
    }

    async fn prepare_revive_receiver(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<Option<Box<dyn crate::PreparedReviveScope>>> {
        self.for_handle(handle)?.prepare_revive_receiver(handle, receiver).await
    }

    async fn challenge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        owner: &crate::owner_protocol::SandboxTransportOwner,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerChallenge> {
        self.for_handle(handle)?.challenge_sandbox_owner(handle, owner).await
    }

    async fn confirm_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        confirmation: &crate::owner_protocol::SandboxOwnerConfirmation,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerAcknowledgement> {
        self.for_handle(handle)?.confirm_sandbox_owner(handle, confirmation).await
    }

    fn desktop_ownership(
        &self,
        handle: &RuntimeHandle,
    ) -> Option<&dyn crate::desktop_ownership::DesktopOwnedRuntime> {
        self.for_handle(handle).ok()?.desktop_ownership(handle)
    }
    fn capacity_recovery_transport(
        &self,
        handle: &RuntimeHandle,
    ) -> Option<&dyn crate::hosted::CapacityRecoveryNativeTransport> {
        self.for_handle(handle)
            .ok()?
            .capacity_recovery_transport(handle)
    }

    fn stale_turn_producer(
        &self,
        handle: &RuntimeHandle,
    ) -> Option<&dyn crate::stale_turn::StaleTurnProducer> {
        self.for_handle(handle).ok()?.stale_turn_producer(handle)
    }

    async fn hydrate_retained_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        boot_id: Option<&str>,
    ) -> Result<crate::hosted::NativeRuntimeHydration> {
        self.verify_retained_home_route(handle, &home.request)?;
        self.for_handle(handle)?.hydrate_retained_runtime(handle, request, home, boot_id).await
    }

    async fn publish_retained_runtime(
        &self,
        handle: &RuntimeHandle,
        home: &HomeVolumeAttachment,
        hydration: &crate::hosted::NativeRuntimeHydration,
        authority: &dyn crate::RetainedRuntimeAuthority,
        publish: &mut (dyn FnMut() + Send),
    ) -> Result<()> {
        self.verify_retained_home_route(handle, &home.request)?;
        self.for_handle(handle)?.publish_retained_runtime(handle, home, hydration, authority, publish).await
    }

    async fn read_file_with_binding(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
        request: &crate::AgentFileReadRequest,
    ) -> Result<Option<crate::AgentFileReadReceipt>> {
        self.for_handle(handle)?
            .read_file_with_binding(handle, home, request)
            .await
    }
    async fn open_desktop(&self, handle: &RuntimeHandle) -> Result<crate::DesktopConnectionHandle> {
        self.for_handle(handle)?.open_desktop(handle).await
    }

    async fn inspect_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<Option<super::super::NonexecutingRuntimeProof>> {
        self.verify_retained_home_route(handle, &home.request)?;
        self.for_handle(handle)?
            .inspect_nonexecuting_runtime(handle, request, home)
            .await
    }

    async fn verify_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        proof: &super::super::NonexecutingRuntimeProof,
    ) -> Result<()> {
        self.verify_retained_home_route(handle, &home.request)?;
        self.for_handle(handle)?
            .verify_nonexecuting_runtime(handle, request, home, proof)
            .await
    }

    async fn suspend_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        proof: &super::super::NonexecutingRuntimeProof,
    ) -> Result<()> {
        self.verify_retained_home_route(handle, &home.request)?;
        self.for_handle(handle)?
            .suspend_nonexecuting_runtime(handle, request, home, proof)
            .await
    }

    async fn run_recovery_command(
        &self,
        handle: &RuntimeHandle,
        command: &super::super::RuntimeRecoveryCommand,
    ) -> Result<Vec<u8>> {
        self.for_handle(handle)?
            .run_recovery_command(handle, command)
            .await
    }

    fn run_recovery_command_admitted<'a>(
        &'a self,
        handle: &'a RuntimeHandle,
        command: OwnedWork<super::super::RuntimeRecoveryCommand>,
        policy: &IngressOwnershipPolicy,
    ) -> std::result::Result<AdmittedOperation<'a, Vec<u8>>, AdmittedError> {
        self.admitted_backend(handle, &command, policy)?
            .run_recovery_command_admitted(handle, command, policy)
    }

    async fn reserve_home_request(
        &self,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::HomeVolumeRequest> {
        self.reserve_routed_home(request, home).await
    }
    async fn verify_home_route(
        &self,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        self.verify_allocation_home_route(request, home).await
    }
    fn native_pools(&self) -> Option<&dyn crate::agent_sandbox::NativePoolControl> {
        self.agent_sandbox
            .as_deref()
            .and_then(|backend| backend.native_pools())
    }
    fn verify_retained_home_route(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        self.check_retained_home_route(handle, home)
    }
    fn native_pools_for_home(
        &self,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<&dyn crate::agent_sandbox::NativePoolControl>> {
        self.routed_native_pools_for_home(home)
    }
    async fn select_native_pool(
        &self,
        request: &ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<crate::agent_sandbox::NativePoolBinding>> {
        self.require_home_routes(home)?;
        let selected = self.allocation_provider(request).await?;
        self.select(selected)?
            .select_native_pool(request, image, home)
            .await
    }
    async fn select_native_canary_pool(
        &self,
        request: &ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::agent_sandbox::NativePoolBinding> {
        self.select_routed_canary_pool(request, image, home).await
    }

    async fn validate_funding(
        &self,
        request: &ProviderSandboxRequest,
        existing: Option<&RuntimeHandle>,
    ) -> Result<()> {
        self.validate_routed_funding(request, existing).await
    }
    async fn set_runtime_deadline(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        until: u64,
    ) -> Result<()> {
        self.for_handle(handle)?
            .set_runtime_deadline(handle, request, until)
            .await
    }

    async fn provision(&self, request: ProviderSandboxRequest) -> Result<RuntimeHandle> {
        self.allocation_backend(&request).await?.provision(request).await
    }
    async fn provision_with_home(
        &self,
        request: ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<RuntimeHandle> {
        self.allocation_backend(&request).await?
            .provision_with_home(request, home)
            .await
    }
    async fn probe_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        owner: &crate::owner_protocol::TransportOwner,
    ) -> Result<crate::RetirementReceiverProbe> {
        self.retirement_backend(handle, home)?
            .probe_retirement_receiver(handle, request, home, owner)
            .await
    }
    async fn challenge_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        receiver: &crate::receiver_failure::RetirementReceiver,
    ) -> Result<bool> {
        self.retirement_backend(handle, home)?
            .challenge_retirement_receiver(handle, request, home, receiver)
            .await
    }
    async fn retire_verified(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        receiver: Option<&crate::RetirementPod>,
    ) -> Result<()> {
        self.retirement_backend(handle, home)?
            .retire_verified(handle, request, home, receiver)
            .await
    }
    async fn verify_retired(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<()> {
        self.retirement_backend(handle, home)?
            .verify_retired(handle, home)
            .await
    }
    async fn teardown_retained(&self, handle: &RuntimeHandle) -> Result<()> {
        self.for_handle(handle)?.teardown_retained(handle).await
    }
    fn retained_startup_policy(&self) -> Option<&dyn crate::hosted::HostedRetainedStartupPolicy> {
        Some(self)
    }
    async fn upgrade_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<()> {
        self.for_handle(handle)?
            .upgrade_with_home(handle, previous, next, home)
            .await
    }
    async fn provision_receipted(
        &self,
        request: ProviderSandboxRequest,
        op: &str,
        digest: &str,
    ) -> Result<RuntimeProvisionReceipt> {
        let selected = self.allocation_provider(&request).await?;
        self.select(selected)?
            .provision_receipted(request, op, digest)
            .await
    }
    async fn supports_journaled_create(&self, request: &ProviderSandboxRequest) -> Result<bool> {
        let identity = crate::hosted::provider_request_identity(request)?;
        let Some(provider) = self.routing.preview(
            &identity.sandbox_id, identity.generation, self.allocate_agent_sandbox,
        ).await? else {
            return Ok(false);
        };
        self.select(provider)?.supports_journaled_create(request).await
    }
    async fn finalize_create_allocation(
        &self,
        rollback: &crate::create_allocation::CreateAllocationRollback,
        journal: &dyn crate::create_allocation::AllocationRollbackJournal,
    ) -> Result<Option<crate::create_allocation::CreateAllocationFinality>> {
        let Some(backend) = &self.agent_sandbox else {
            return Ok(None);
        };
        backend.finalize_create_allocation(rollback, journal).await
    }
    async fn finalize_runtime(
        &self,
        original: &RuntimeProvisionReceipt,
        op: &str,
    ) -> Result<RuntimeFinalityReceipt> {
        self.for_handle(original.handle())?
            .finalize_runtime(original, op)
            .await
    }
    async fn runtime_termination(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<crate::RuntimeTermination>> {
        self.for_handle(handle)?.runtime_termination(handle).await
    }

    async fn runtime_exists_for_sandbox(&self, sandbox_id: &str) -> Result<bool> {
        self.runtime_exists_in_any_provider(sandbox_id).await
    }

    async fn inventory(&self) -> Result<Vec<RuntimeObservation>> {
        self.inventory_all_providers().await
    }
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<RuntimeObservation>> {
        self.for_handle(handle)?.adopt(handle, request).await
    }
    async fn adopt_with_home(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<Option<RuntimeObservation>> {
        self.for_handle(handle)?
            .adopt_with_home(handle, request, home)
            .await
    }
    async fn inspect_native_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<Option<RuntimeInspection>> {
        self.for_handle(handle)?
            .inspect_native_runtime(handle, request, home)
            .await
    }
    async fn inspect_native_runtime_after(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        admission: &crate::InspectionAdmission,
    ) -> Result<Option<RuntimeInspection>> {
        self.for_handle(handle)?
            .inspect_native_runtime_after(handle, request, home, admission)
            .await
    }

    async fn reclaim(&self, observation: &RuntimeObservation) -> Result<()> {
        self.for_handle(&observation.handle)?
            .reclaim(observation)
            .await
    }
    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &crate::hosted::HostedMutation,
    ) -> crate::Result<crate::hosted::HostedMutationReceipt> {
        self.for_handle(handle)?
            .exchange_mutation(handle, request)
            .await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame> {
        self.for_handle(handle)?.exchange(handle, request).await
    }

    fn exchange_admitted<'a>(
        &'a self,
        handle: &'a RuntimeHandle,
        request: OwnedWork<RequestFrame>,
        policy: &IngressOwnershipPolicy,
    ) -> std::result::Result<AdmittedOperation<'a, ResponseFrame>, AdmittedError> {
        self.admitted_backend(handle, &request, policy)?
            .exchange_admitted(handle, request, policy)
    }
    async fn export_agent_history(
        &self,
        handle: &RuntimeHandle,
        agent: &AgentSlot,
    ) -> Result<Vec<u8>> {
        self.for_handle(handle)?
            .export_agent_history(handle, agent)
            .await
    }
    #[allow(clippy::too_many_arguments)]
    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &crate::AgentSlot,
        authority_fence: u64,
        conversation_id: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::Result<ConversationChannel> {
        self.for_handle(handle)?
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
        self.for_handle(handle)?.teardown(handle).await
    }
}

#[cfg(test)]
#[path = "runtime_routing_backend_ingress_tests.rs"]
mod ingress_tests;

#[path = "retained_startup_policy_routing_binding.rs"]
mod retained_policy;
    };
}
