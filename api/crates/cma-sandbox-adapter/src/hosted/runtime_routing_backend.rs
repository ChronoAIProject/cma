//! Preserve each runtime and home provider through creation and recovery.

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_runtime_routing_binding {
    () => {
use super::*;
use $crate::runtime_routing_backend_ingress::{admitted_runtime_route, AdmittedRuntimeRoute};
use cma_sandbox_contract::ingress_budget::{AdmissionRefusal, AdmittedError, AdmittedOperation, IngressOwnershipPolicy, OwnedWork};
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

$crate::routing_hosted_backend! {
    // formal: no decision — Forward the complete original handle batch to the lower capacity observation.
    fn startup_binding_headroom(&self, handles: &[RuntimeHandle]) -> Option<usize> {
        self.batch_startup_binding_headroom(handles)
    }
    // formal: no decision — Read the original handle and receiver through the resolved provider.
    async fn read_sandbox_owner_watermark(
        &self,
        handle: &RuntimeHandle,
        receiver: &cma_runtime_wire::wire::v4::RuntimeIdentity,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
        self.for_handle(handle)?.read_sandbox_owner_watermark(handle, receiver).await
    }

    // formal: no decision — Forward the original handle and receiver through the resolved provider.
    async fn prepare_revive_receiver(
        &self,
        handle: &RuntimeHandle,
        receiver: &cma_runtime_wire::wire::v4::RuntimeIdentity,
    ) -> crate::Result<Option<Box<dyn cma_sandbox_contract::revive_receiver::PreparedReviveScope>>> {
        self.for_handle(handle)?.prepare_revive_receiver(handle, receiver).await
    }

    // formal: no decision — Forward the original owner challenge to the resolved provider.
    async fn challenge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        owner: &crate::owner_protocol::SandboxTransportOwner,
        startup_receiver: bool,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerChallenge> {
        self.for_handle(handle)?.challenge_sandbox_owner(handle, owner, startup_receiver).await
    }

    // formal: no decision — Forward the original owner confirmation to the resolved provider.
    async fn confirm_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        confirmation: &crate::owner_protocol::SandboxOwnerConfirmation,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerAcknowledgement> {
        self.for_handle(handle)?.confirm_sandbox_owner(handle, confirmation).await
    }

    // formal: no decision — Return the exact optional desktop authority exposed by the resolved provider.
    fn desktop_ownership(
        &self,
        handle: &RuntimeHandle,
    ) -> Option<&dyn crate::desktop_ownership::DesktopOwnedRuntime> {
        self.for_handle(handle).ok()?.desktop_ownership(handle)
    }
    // formal: no decision — Return the exact optional recovery transport exposed by the resolved provider.
    fn capacity_recovery_transport(
        &self,
        handle: &RuntimeHandle,
    ) -> Option<&dyn crate::hosted::live::CapacityRecoveryNativeTransport> {
        self.for_handle(handle)
            .ok()?
            .capacity_recovery_transport(handle)
    }

    // formal: no decision — Return the exact optional stale-turn producer exposed by the resolved provider.
    fn stale_turn_producer(
        &self,
        handle: &RuntimeHandle,
    ) -> Option<&dyn crate::stale_turn::StaleTurnProducer> {
        self.for_handle(handle).ok()?.stale_turn_producer(handle)
    }

    // formal: no decision — Require the original Home route before forwarding to the resolved provider.
    async fn hydrate_retained_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        boot_id: Option<&str>,
    ) -> Result<crate::hosted::live::NativeRuntimeHydration> {
        self.verify_retained_home_route(handle, &home.request)?;
        self.for_handle(handle)?.hydrate_retained_runtime(handle, request, home, boot_id).await
    }

    // formal: no decision — Require the original Home route before forwarding publication and authority to the resolved provider.
    async fn publish_retained_runtime(
        &self,
        handle: &RuntimeHandle,
        home: &HomeVolumeAttachment,
        hydration: &crate::hosted::live::NativeRuntimeHydration,
        authority: &dyn crate::RetainedRuntimeAuthority,
        publish: &mut (dyn FnMut() + Send),
    ) -> Result<()> {
        self.verify_retained_home_route(handle, &home.request)?;
        self.for_handle(handle)?.publish_retained_runtime(handle, home, hydration, authority, publish).await
    }

    // formal: no decision — Forward the original handle, Home and file request through the resolved provider.
    async fn read_file_with_binding(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
        request: &cma_runtime_wire::agent_filesystem::AgentFileReadRequest,
    ) -> Result<Option<cma_runtime_wire::agent_filesystem::AgentFileReadReceipt>> {
        self.for_handle(handle)?
            .read_file_with_binding(handle, home, request)
            .await
    }
    // formal: no decision — Forward the original desktop handle to its resolved provider.
    async fn open_desktop(&self, handle: &RuntimeHandle) -> Result<crate::DesktopConnectionHandle> {
        self.for_handle(handle)?.open_desktop(handle).await
    }

    // formal: no decision — Require the original Home route before forwarding the exact observation request.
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

    // formal: no decision — Require the original Home route before forwarding the complete proof for readback.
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

    // formal: no decision — Require the original Home route before forwarding the complete proof and suspension request.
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

    // formal: no decision — Forward the original bounded recovery request to the resolved provider.
    async fn run_recovery_command(
        &self,
        handle: &RuntimeHandle,
        command: &super::super::RuntimeRecoveryCommand,
    ) -> Result<Vec<u8>> {
        self.for_handle(handle)?
            .run_recovery_command(handle, command)
            .await
    }

    // formal: no decision — Require the original admitted backend before forwarding the owned command and policy.
    fn run_recovery_command_admitted<'a>(
        &'a self,
        handle: &'a RuntimeHandle,
        command: OwnedWork<super::super::RuntimeRecoveryCommand>,
        policy: &IngressOwnershipPolicy,
    ) -> std::result::Result<AdmittedOperation<'a, Vec<u8>>, AdmittedError> {
        self.admitted_backend(handle, &command, policy)?
            .run_recovery_command_admitted(handle, command, policy)
    }

    // formal: no decision — Forward the original request and Home to the routed reservation port.
    async fn reserve_home_request(
        &self,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::HomeVolumeRequest> {
        self.reserve_routed_home(request, home).await
    }
    // formal: no decision — Forward the original request and Home to the allocation route validator.
    async fn verify_home_route(
        &self,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        self.verify_allocation_home_route(request, home).await
    }
    // formal: no decision — Read the exact optional native pool capability of the configured native backend.
    fn native_pools(&self) -> Option<&dyn crate::agent_sandbox::native::NativePoolControl> {
        self.agent_sandbox
            .as_deref()
            .and_then(|backend| backend.native_pools())
    }
    // formal: no decision — Forward the original retained handle and Home to the route validator.
    fn verify_retained_home_route(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        self.check_retained_home_route(handle, home)
    }
    // formal: no decision — Forward the original Home to the routed pool authority port.
    fn native_pools_for_home(
        &self,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<&dyn crate::agent_sandbox::native::NativePoolControl>> {
        self.routed_native_pools_for_home(home)
    }
    // formal: no decision — Require the original Home configuration and allocate through the recorded provider before forwarding.
    async fn select_native_pool(
        &self,
        request: &ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<crate::agent_sandbox::native::NativePoolBinding>> {
        self.require_home_routes(home)?;
        let selected = self.allocation_provider(request).await?;
        self.select(selected)?
            .select_native_pool(request, image, home)
            .await
    }
    // formal: no decision — Forward the original allocation request and Home to the canary selector.
    async fn select_native_canary_pool(
        &self,
        request: &ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::agent_sandbox::native::NativePoolBinding> {
        self.select_routed_canary_pool(request, image, home).await
    }

    // formal: no decision — Forward the original funded request and optional existing handle to the routed authority.
    async fn validate_funding(
        &self,
        request: &ProviderSandboxRequest,
        existing: Option<&RuntimeHandle>,
    ) -> Result<()> {
        self.validate_routed_funding(request, existing).await
    }
    // formal: no decision — Forward the original handle, request and deadline through the resolved provider.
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

    // formal: no decision — Allocate through the persisted route and forward the original provider request.
    async fn provision(&self, request: ProviderSandboxRequest) -> Result<RuntimeHandle> {
        self.allocation_backend(&request).await?.provision(request).await
    }
    // formal: no decision — Allocate through the persisted route and forward the original provider request with its Home.
    async fn provision_with_home(
        &self,
        request: ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<RuntimeHandle> {
        self.allocation_backend(&request).await?
            .provision_with_home(request, home)
            .await
    }
    // formal: no decision — Require the original retained retirement route before forwarding the receiver probe.
    async fn probe_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        owner: &crate::owner_protocol::TransportOwner,
    ) -> Result<cma_sandbox_contract::runtime_retirement::RetirementReceiverProbe> {
        self.retirement_backend(handle, home)?
            .probe_retirement_receiver(handle, request, home, owner)
            .await
    }
    // formal: no decision — Require the original retained retirement route before forwarding the receiver challenge.
    async fn challenge_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        receiver: &cma_sandbox_contract::runtime_retirement::RetirementReceiver,
    ) -> Result<bool> {
        self.retirement_backend(handle, home)?
            .challenge_retirement_receiver(handle, request, home, receiver)
            .await
    }
    // formal: no decision — Require the original retained retirement route before forwarding the request, Home and proof.
    async fn retire_verified(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        receiver: Option<&cma_sandbox_contract::runtime_retirement::RetirementPod>,
    ) -> Result<()> {
        self.retirement_backend(handle, home)?
            .retire_verified(handle, request, home, receiver)
            .await
    }
    // formal: no decision — Require the original retained retirement route before forwarding finality observation.
    async fn verify_retired(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<()> {
        self.retirement_backend(handle, home)?
            .verify_retired(handle, home)
            .await
    }
    // formal: no decision — Forward the exact retained handle to its resolved provider.
    async fn teardown_retained(&self, handle: &RuntimeHandle) -> Result<()> {
        self.for_handle(handle)?.teardown_retained(handle).await
    }
    // formal: no decision — Return the original unconditional self implementation of retained startup capability.
    fn retained_startup_policy(&self) -> Option<&dyn crate::hosted::live::HostedRetainedStartupPolicy> {
        Some(self)
    }
    // formal: no decision — Forward the original predecessor, successor and Home to the resolved backend.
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
    // formal: no decision — Resolve the original persisted allocation route before forwarding request, operation and digest.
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
    // formal: blocked — Observe the original route preview and only query that provider if one exists. | Routing store and provider capability port | Preserve false on absent preview and the original error. | unknown_creation_retry_keeps_original_backend_across_default_change
    async fn supports_journaled_create(&self, request: &ProviderSandboxRequest) -> Result<bool> {
        let identity = crate::hosted::provider_request_identity(request)?;
        let Some(provider) = self.routing.preview(
            &identity.sandbox_id, identity.generation, self.allocate_agent_sandbox,
        ).await? else {
            return Ok(false);
        };
        self.select(provider)?.supports_journaled_create(request).await
    }
    // formal: blocked — Observe original native backend configuration before dispatching allocation finality. | Provider finality and rollback journal effects | Preserve absent result when the native backend is absent. | durable_provider_conflict_refuses_both_runtime_dispatch_paths_before_backend_creation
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
    // formal: no decision — Use the handle in the original receipt to forward finality and the operation.
    async fn finalize_runtime(
        &self,
        original: &RuntimeProvisionReceipt,
        op: &str,
    ) -> Result<RuntimeFinalityReceipt> {
        self.for_handle(original.handle())?
            .finalize_runtime(original, op)
            .await
    }
    // formal: no decision — Forward the original handle to the resolved provider termination port.
    async fn runtime_termination(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<cma_sandbox_contract::runtime::RuntimeTermination>> {
        self.for_handle(handle)?.runtime_termination(handle).await
    }

    // formal: no decision — Forward the exact Sandbox identity to the original multi-provider existence port.
    async fn runtime_exists_for_sandbox(&self, sandbox_id: &str) -> Result<bool> {
        self.runtime_exists_in_any_provider(sandbox_id).await
    }

    // formal: no decision — Forward to the original multi-provider inventory port.
    async fn inventory(&self) -> Result<Vec<RuntimeObservation>> {
        self.inventory_all_providers().await
    }
    // formal: no decision — Forward the original handle and request to the resolved provider.
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<RuntimeObservation>> {
        self.for_handle(handle)?.adopt(handle, request).await
    }
    // formal: no decision — Forward the original handle, request and Home to the resolved provider.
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
    // formal: no decision — Forward the unchanged native inspection inputs to the resolved provider.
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
    // formal: no decision — Forward the same retained inspection inputs and admission to the resolved provider.
    async fn inspect_native_runtime_after(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        admission: &cma_sandbox_contract::inspection_admission::InspectionAdmission,
    ) -> Result<Option<RuntimeInspection>> {
        self.for_handle(handle)?
            .inspect_native_runtime_after(handle, request, home, admission)
            .await
    }

    // formal: no decision — Use the handle carried by the original observation and forward that observation.
    async fn reclaim(&self, observation: &RuntimeObservation) -> Result<()> {
        self.for_handle(&observation.handle)?
            .reclaim(observation)
            .await
    }
    // formal: no decision — Forward the original mutation and handle through the resolved provider.
    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &$crate::hosted_control_values::HostedMutation,
    ) -> crate::Result<$crate::hosted_control_values::HostedMutationReceipt> {
        self.for_handle(handle)?
            .exchange_mutation(handle, request)
            .await
    }

    // formal: no decision — Forward the original request frame and handle through the resolved provider.
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame> {
        self.for_handle(handle)?.exchange(handle, request).await
    }

    // formal: no decision — Require the original admitted backend before forwarding the owned request and policy.
    fn exchange_admitted<'a>(
        &'a self,
        handle: &'a RuntimeHandle,
        request: OwnedWork<RequestFrame>,
        policy: &IngressOwnershipPolicy,
    ) -> std::result::Result<AdmittedOperation<'a, ResponseFrame>, AdmittedError> {
        self.admitted_backend(handle, &request, policy)?
            .exchange_admitted(handle, request, policy)
    }
    // formal: no decision — Forward the original handle and Agent slot through the resolved provider.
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
    // formal: no decision — Forward every original attachment identity and settings field through the resolved provider.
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
    // formal: no decision — Forward the original handle to its resolved provider teardown port.
    async fn teardown(&self, handle: &RuntimeHandle) -> Result<()> {
        self.for_handle(handle)?.teardown(handle).await
    }
}


    };
}
