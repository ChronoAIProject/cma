//! Hosted lifecycle API with the caller's concrete pool, transport and authority types.
mod agent_runtime;

#[doc(hidden)]
#[macro_export]
macro_rules! hosted_backend_interfaces {
    () => {
    pub use $crate::hosted_control_values::{HostedMutation, HostedMutationReceipt};
    use $crate::provider_model::ProviderSandboxRequest;
    use cma_runtime_wire::wire::{v4, RequestFrame, ResponseFrame};
    use crate::{ConversationChannel, ConversationUpdate, Result, RuntimeHandle, RuntimeObservation};
    use super::RuntimeRecoveryCommand;
    use tokio::sync::mpsc;

    $crate::hosted_agent_runtime_interfaces!();

$crate::hosted_backend! {
    bootstrap_runtime(BootstrapRuntimeRequest) -> BootstrapRuntimeResponse as Bootstrap;
    bootstrap_prepared_runtime(BootstrapPreparedRuntimeRequest) -> BootstrapPreparedRuntimeResponse as BootstrapPrepared;
    initialize_workspace(InitializeWorkspaceRequest) -> InitializeWorkspaceResponse as InitializeWorkspace;
    remove_workspace(RemoveWorkspaceRequest) -> RemoveWorkspaceResponse as RemoveWorkspace;
    open_agent_complete(OpenAgentCompleteRequest) -> OpenAgentCompleteResponse as OpenComplete;
    purge_agent_slot(PurgeAgentSlotRequest) -> PurgeAgentSlotResponse as PurgeSlot;
    restore_and_reopen_batch(RestoreAndReopenBatchRequest) -> RestoreAndReopenBatchResponse as RestoreAndReopen;
    prepare_agent_resources(PrepareAgentResourcesRequest) -> PrepareAgentResourcesResponse as PrepareResources;
    restart_agent(RestartAgentRequest) -> RestartAgentResponse as Restart;
    stop_agent(StopAgentRequest) -> StopAgentResponse as Stop;
    install_skill(InstallSkillRequest) -> InstallSkillResponse as InstallSkill;
    rotate_credential(RotateCredentialRequest) -> RotateCredentialResponse as RotateCredential;
    {
    async fn read_open_agent_notice(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::wire::v4::ReadOpenAgentNoticeRequest,
    ) -> crate::Result<crate::wire::v4::ReadOpenAgentNoticeResponse> {
        Err(crate::AdapterError::Unsupported("pre-Ready Open notices are unavailable".into()))
    }

    async fn exchange_mutation(
        &self,
        _handle: &RuntimeHandle,
        _request: &HostedMutation,
    ) -> Result<HostedMutationReceipt> {
        Err(crate::AdapterError::Unsupported(
            "fenced runtime mutations are unavailable".into(),
        ))
    }

    fn stale_turn_producer(
        &self,
        _handle: &RuntimeHandle,
    ) -> Option<&dyn crate::stale_turn::StaleTurnProducer> {
        None
    }

    /// Snapshot only: the caller must exclude all other binding-cache writers until done.
    fn startup_binding_headroom(&self, _handles: &[RuntimeHandle]) -> Option<usize> {
        None
    }
    fn desktop_ownership(
        &self,
        _: &RuntimeHandle,
    ) -> Option<&dyn crate::desktop_ownership::DesktopOwnedRuntime> {
        None
    }
    /// Present only when this backend supplies an independent native proof.
    fn capacity_recovery_transport(
        &self,
        _handle: &RuntimeHandle,
    ) -> Option<&dyn super::CapacityRecoveryNativeTransport> {
        None
    }

    async fn hydrate_retained_runtime(
        &self,
        _: &RuntimeHandle,
        _: &ProviderSandboxRequest,
        _: &crate::HomeVolumeAttachment,
        _: Option<&str>,
    ) -> Result<crate::hosted::NativeRuntimeHydration> {
        Err(crate::AdapterError::Unsupported("retained runtime binding is unavailable".into()))
    }

    async fn publish_retained_runtime(
        &self,
        _: &RuntimeHandle,
        _: &crate::HomeVolumeAttachment,
        _: &crate::hosted::NativeRuntimeHydration,
        _: &dyn crate::RetainedRuntimeAuthority,
        _: &mut (dyn FnMut() + Send),
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported("retained runtime publication is unavailable".into()))
    }

    async fn read_file_with_binding(
        &self,
        _handle: &RuntimeHandle,
        _home: &crate::HomeVolumeAttachment,
        _request: &crate::AgentFileReadRequest,
    ) -> Result<Option<crate::AgentFileReadReceipt>> {
        Ok(None)
    }

    async fn open_desktop(
        &self,
        _handle: &RuntimeHandle,
    ) -> Result<crate::DesktopConnectionHandle> {
        Err(crate::AdapterError::Unsupported(
            "runtime desktop is unavailable".into(),
        ))
    }

    async fn reserve_home_request(
        &self,
        _runtime: &ProviderSandboxRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::HomeVolumeRequest> {
        Ok(home.clone())
    }
    async fn verify_home_route(
        &self,
        _runtime: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        Ok(())
    }
    fn verify_retained_home_route(
        &self,
        _handle: &RuntimeHandle,
        _home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        Ok(())
    }
    fn native_pools(&self) -> Option<&dyn crate::agent_sandbox::NativePoolControl> {
        None
    }
    /// Resolve pool authority from the durable home before claim recovery or cleanup.
    fn native_pools_for_home(
        &self,
        _home: &crate::HomeVolumeRequest,
    ) -> Result<Option<&dyn crate::agent_sandbox::NativePoolControl>> {
        Ok(self.native_pools())
    }
    async fn select_native_pool(
        &self,
        _request: &ProviderSandboxRequest,
        _image: &crate::RuntimeImage,
        _home: &crate::HomeVolumeRequest,
    ) -> Result<Option<crate::agent_sandbox::NativePoolBinding>> {
        Ok(None)
    }
    async fn select_native_canary_pool(
        &self,
        _request: &ProviderSandboxRequest,
        _image: &crate::RuntimeImage,
        _home: &crate::HomeVolumeRequest,
    ) -> Result<crate::agent_sandbox::NativePoolBinding> {
        Err(crate::AdapterError::Unsupported(
            "native canary allocation requires a native backend".into(),
        ))
    }

    async fn validate_funding(
        &self,
        request: &ProviderSandboxRequest,
        _existing: Option<&RuntimeHandle>,
    ) -> Result<()> {
        if cma_sandbox_adapter::hosted_backend_policy::funded_deadline(request.funded_until) {
            return Err(crate::AdapterError::Unsupported(
                "funded provider deadlines are unavailable".into(),
            ));
        }
        Ok(())
    }
    async fn set_runtime_deadline(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _until: u64,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "funded provider deadlines are unavailable".into(),
        ))
    }

    async fn provision(&self, request: ProviderSandboxRequest) -> Result<RuntimeHandle>;
    /// Carry persisted home identity through provisioning without rediscovering it.
    /// Backends must still prove current resource authority before any effect.
    async fn provision_with_home(
        &self,
        request: ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
    ) -> Result<RuntimeHandle> {
        self.provision(request).await
    }
    async fn teardown_retained(&self, _handle: &RuntimeHandle) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "retained provider deletion is unavailable".into(),
        ))
    }
    async fn probe_retirement_receiver(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
        _owner: &crate::owner_protocol::TransportOwner,
    ) -> Result<crate::RetirementReceiverProbe> {
        Ok(crate::RetirementReceiverProbe::Inconclusive)
    }
    async fn challenge_retirement_receiver(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
        _receiver: &crate::receiver_failure::RetirementReceiver,
    ) -> Result<bool> {
        Err(crate::AdapterError::Unsupported(
            "native retirement challenge is unavailable".into(),
        ))
    }
    /// A receiver fences a running Sandbox. Its absence requires proved suspension.
    async fn retire_verified(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
        _receiver: Option<&crate::RetirementPod>,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "verified provider retirement is unavailable".into(),
        ))
    }
    async fn verify_retired(
        &self,
        _handle: &RuntimeHandle,
        _home: &crate::HomeVolumeAttachment,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "provider retirement finality is unavailable".into(),
        ))
    }
    async fn suspend(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "provider suspension is unavailable".into(),
        ))
    }
    async fn verify_suspended(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _for_retirement: bool,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "provider suspension observation is unavailable".into(),
        ))
    }
    fn retained_startup_policy(&self) -> Option<&dyn super::HostedRetainedStartupPolicy> {
        None
    }
    async fn resume(
        &self,
        _handle: &RuntimeHandle,
        _previous: &ProviderSandboxRequest,
        _next: &ProviderSandboxRequest,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "provider resumption is unavailable".into(),
        ))
    }
    /// Pass durable home authority to providers that can prove retained resources together.
    async fn resume_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
    ) -> Result<()> {
        self.resume(handle, previous, next).await
    }
    async fn upgrade_with_home(
        &self,
        _handle: &RuntimeHandle,
        _previous: &ProviderSandboxRequest,
        _next: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "native runtime upgrades are unavailable".into(),
        ))
    }
    async fn provision_receipted(
        &self,
        _request: ProviderSandboxRequest,
        _operation_id: &str,
        _request_sha256: &str,
    ) -> Result<crate::RuntimeProvisionReceipt> {
        Err(crate::AdapterError::Unsupported(
            "original hosted provider receipts are unavailable".into(),
        ))
    }
    async fn supports_journaled_create(&self, _request: &ProviderSandboxRequest) -> Result<bool> {
        Ok(false)
    }
    async fn finalize_create_allocation(
        &self,
        _rollback: &crate::create_allocation::CreateAllocationRollback,
        _journal: &dyn crate::create_allocation::AllocationRollbackJournal,
    ) -> Result<Option<crate::create_allocation::CreateAllocationFinality>> {
        Ok(None)
    }
    async fn finalize_runtime(
        &self,
        _original: &crate::RuntimeProvisionReceipt,
        _operation_id: &str,
    ) -> Result<crate::RuntimeFinalityReceipt> {
        Err(crate::AdapterError::Unsupported(
            "hosted provider finality is unavailable".into(),
        ))
    }

    async fn runtime_termination(
        &self,
        _handle: &RuntimeHandle,
    ) -> Result<Option<crate::RuntimeTermination>> {
        Ok(None)
    }

    /// Return false only after proving runtime absence for this Sandbox.
    async fn runtime_exists_for_sandbox(&self, _sandbox_id: &str) -> Result<bool> {
        Err(crate::AdapterError::Unsupported(
            "hosted runtime existence checks are not supported".into(),
        ))
    }

    async fn inventory(&self) -> Result<Vec<RuntimeObservation>> {
        Err(crate::AdapterError::Unsupported(
            "hosted runtime inventory is not supported".into(),
        ))
    }

    async fn adopt(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
    ) -> Result<Option<RuntimeObservation>> {
        Err(crate::AdapterError::Unsupported(
            "hosted runtime adoption is not supported".into(),
        ))
    }

    /// A persisted home supplies identity only; adoption still proves live authority.
    async fn adopt_with_home(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
    ) -> Result<Option<RuntimeObservation>> {
        self.adopt(handle, request).await
    }

    /// Optional native optimization. None selects the unchanged full adoption path.
    /// The returned observation must include status; caller rechecks home afterward.
    async fn inspect_native_runtime(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
    ) -> Result<Option<crate::RuntimeInspection>> {
        Ok(None)
    }

    /// Opt-in preparation must gate all binding, assignment and status dispatch.
    async fn inspect_native_runtime_after(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        admission: &crate::InspectionAdmission,
    ) -> Result<Option<crate::RuntimeInspection>> {
        admission.wait().await?;
        self.inspect_native_runtime(handle, request, home).await
    }

    /// Fresh observation only; this must never bind or start a runtime process.
    async fn inspect_nonexecuting_runtime(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
    ) -> Result<Option<super::NonexecutingRuntimeProof>> {
        Err(crate::AdapterError::Unsupported(
            "nonexecuting runtime inspection".into(),
        ))
    }

    /// Replay the complete provider proof immediately before the admitted action.
    async fn verify_nonexecuting_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        proof: &super::NonexecutingRuntimeProof,
    ) -> Result<()> {
        if self
            .inspect_nonexecuting_runtime(handle, request, home)
            .await?
            .as_ref()
            != Some(proof)
        {
            return Err(crate::AdapterError::Rejected(
                "nonexecuting runtime evidence changed".into(),
            ));
        }
        Ok(())
    }

    /// Revalidate the complete fresh observation immediately before a suspension
    /// CAS using its original object UID/resourceVersion. No generic fallback.
    async fn suspend_nonexecuting_runtime(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
        _proof: &super::NonexecutingRuntimeProof,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "nonexecuting runtime suspension".into(),
        ))
    }

    /// Internal bounded provider maintenance on the exact existing runtime.
    /// Only the lifecycle adapter may authorize the provider-rendered command.
    /// Implementations must fence resource identity, bound I/O and duration,
    /// and require successful termination before returning stdout.
    async fn run_recovery_command(
        &self,
        _handle: &RuntimeHandle,
        _command: &RuntimeRecoveryCommand,
    ) -> Result<Vec<u8>> {
        Err(crate::AdapterError::Unsupported(
            "runtime recovery commands are not supported".into(),
        ))
    }

    /// Admit command transport, bounded output and errors before constructing
    /// the recovery future. Preserve the legacy identity/termination checks;
    /// allocation custody never authorizes a maintenance command.
    fn run_recovery_command_admitted<'a>(
        &'a self,
        _handle: &'a RuntimeHandle,
        _command: crate::ingress_budget::OwnedWork<RuntimeRecoveryCommand>,
        _policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> std::result::Result<
        crate::ingress_budget::AdmittedOperation<'a, Vec<u8>>,
        crate::ingress_budget::AdmittedError,
    > {
        Err(crate::ingress_budget::AdmittedError::Unsupported(
            "hosted backend has no admitted recovery implementation",
        ))
    }

    async fn reclaim(&self, _observation: &RuntimeObservation) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "hosted runtime reclamation is not supported".into(),
        ))
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame>;

    /// Synchronous admission port: no legacy future construction or transport
    /// fallback. The producer must validate request ownership against `policy`
    /// and cover transport/decode/working overlap before returning owned output.
    fn exchange_admitted<'a>(
        &'a self,
        _handle: &'a RuntimeHandle,
        _request: crate::ingress_budget::OwnedWork<RequestFrame>,
        _policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> std::result::Result<
        crate::ingress_budget::AdmittedOperation<'a, ResponseFrame>,
        crate::ingress_budget::AdmittedError,
    > {
        Err(crate::ingress_budget::AdmittedError::Unsupported(
            "hosted backend has no admitted exchange implementation",
        ))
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
    ) -> Result<ConversationChannel> {
        Err(crate::AdapterError::Unsupported(
            "conversation attachment is unavailable".into(),
        ))
    }

    async fn export_agent_history(
        &self,
        _handle: &RuntimeHandle,
        _agent: &crate::AgentSlot,
    ) -> Result<Vec<u8>> {
        Err(crate::AdapterError::Unsupported(
            "agent history export is not supported".into(),
        ))
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> Result<()>;
    }
}
    };
}
