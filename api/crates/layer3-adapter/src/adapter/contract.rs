use super::*;

/// Drives the complete lifecycle of one sandbox and the agents inside it.
#[async_trait::async_trait]
pub trait SandboxAdapter: Send + Sync {
    /// Advertise only for a qualified runtime producer seal.
    fn stale_turn_producer(&self, _: &RuntimeHandle) -> Option<&dyn StaleTurnProducer> {
        None
    }
    async fn read_sandbox_owner_watermark(
        &self,
        _handle: &RuntimeHandle,
        _receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
        Err(crate::AdapterError::Unsupported(
            "Sandbox ownership watermark is unavailable".into(),
        ))
    }

    /// Reserve the two authenticated transport streams for an admitted Revive.
    /// Backends without an Exec transport use their ordinary receiver path.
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
        _owner: &SandboxTransportOwner,
        _startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge> {
        Err(unsupported("Sandbox ownership exchange is unavailable"))
    }

    async fn confirm_sandbox_owner(
        &self,
        _handle: &RuntimeHandle,
        _confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement> {
        Err(unsupported("Sandbox ownership exchange is unavailable"))
    }

    fn browser(&self) -> Option<&dyn crate::BrowserAdapter> {
        None
    }
    /// Optional provider proof and graceful recovery of unpublished runtimes.
    fn runtime_recovery(&self) -> Option<&dyn crate::RuntimeRecovery> {
        None
    }
    /// Remaining cache entries for an exclusively owned startup batch; not a reservation.
    /// Unknown adapters retain serial initialization. No concurrent cache writers may run.
    fn startup_binding_headroom(&self, _handles: &[RuntimeHandle]) -> Option<usize> {
        None
    }
    fn capabilities(&self) -> AdapterCapabilities;
    async fn open_desktop(&self, _: &RuntimeHandle) -> Result<crate::DesktopConnectionHandle> {
        Err(unsupported("runtime desktop is unavailable"))
    }
    fn desktop_ownership(&self, _: &RuntimeHandle) -> Option<&dyn DesktopOwnedRuntime> {
        None
    }
    async fn desktop_ownership_challenge(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<crate::DesktopOwnershipChallenge> {
        challenge(self.desktop_ownership(handle), handle).await
    }
    async fn open_desktop_owned(
        &self,
        handle: &RuntimeHandle,
        owner: &crate::DesktopOwnership,
        challenge: &crate::DesktopOwnershipChallenge,
    ) -> Result<crate::DesktopConnectionHandle> {
        open(self.desktop_ownership(handle), handle, owner, challenge).await
    }
    /// Optional durable storage authority; absence must never fall back to an empty home.
    fn home_volumes(&self) -> Option<&dyn crate::HomeVolumeStore> {
        None
    }
    /// Persist home authority before allocation; retain runtime and storage policy on retry.
    async fn reserve_home_request(
        &self,
        _runtime: &RuntimeProvisionRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::HomeVolumeRequest> {
        Ok(home.clone())
    }
    /// Verify retained home authority before provider operations that only take a handle.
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
    /// Native Claims, Sandboxes, Pods and PVCs of any generation still attributed
    /// to these Sandboxes; unsupported without a native authority.
    async fn native_sandbox_census(
        &self,
        sandbox_ids: &std::collections::BTreeSet<String>,
    ) -> Result<Vec<String>> {
        match self.native_pools() {
            Some(pools) => pools.sandbox_census(sandbox_ids).await,
            None => Err(unsupported("native Sandbox census is unavailable")),
        }
    }
    /// Resolve pool authority from the durable home before claim recovery or cleanup.
    fn native_pools_for_home(
        &self,
        _home: &crate::HomeVolumeRequest,
    ) -> Result<Option<&dyn crate::agent_sandbox::NativePoolControl>> {
        Ok(self.native_pools())
    }
    /// Select an eligible provider/pool before allocation; persist the returned binding.
    async fn select_native_pool(
        &self,
        _request: &RuntimeProvisionRequest,
        _home: &crate::HomeVolumeRequest,
    ) -> Result<Option<crate::agent_sandbox::NativePoolBinding>> {
        Ok(None)
    }
    /// Bound an adopted runtime to confirmed prepaid coverage. Unsupported
    /// providers must fail closed; callers cannot replace this with a timer.
    async fn set_runtime_deadline(&self, _: &RuntimeAdoptionRequest, _: u64) -> Result<()> {
        Err(unsupported("funded runtime deadlines are unavailable"))
    }
    async fn provision(&self, spec: &SandboxSpec) -> Result<RuntimeHandle>;
    /// Stop the exact runtime Pod while retaining its provider object and volume.
    async fn suspend_runtime(&self, _request: &RuntimeAdoptionRequest) -> Result<()> {
        Err(unsupported("runtime suspension is unavailable"))
    }
    async fn verify_suspended_runtime(&self, _request: &RuntimeAdoptionRequest) -> Result<()> {
        Err(unsupported("runtime suspension observation is unavailable"))
    }
    /// Capture the provider version before persisting dispatch authority.
    async fn prepare_runtime_transition(
        &self,
        _request: &RuntimeAdoptionRequest,
        _operation_id: &str,
        _action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        Err(unsupported("runtime transition permits are unavailable"))
    }
    /// Suspend the exact runtime using the recorded dispatch permit.
    async fn suspend_runtime_with_permit(
        &self,
        _request: &RuntimeAdoptionRequest,
        _permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        Err(unsupported("permitted runtime suspension is unavailable"))
    }
    /// Resume the exact runtime using the recorded dispatch permit.
    async fn resume_runtime_with_permit(
        &self,
        _request: &RuntimeAdoptionRequest,
        _next: &RuntimeProvisionRequest,
        _permit: &RuntimeTransitionPermit,
    ) -> Result<RuntimeHandle> {
        Err(unsupported("permitted runtime resumption is unavailable"))
    }
    /// Invalidate the recorded provider version before checking physical state.
    async fn fence_runtime_transition(
        &self,
        _request: &RuntimeAdoptionRequest,
        _permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        Err(unsupported("runtime transition fencing is unavailable"))
    }
    /// Optional startup policy control for an admitted retained home.
    fn retained_startup_policy(&self) -> Option<&dyn crate::RetainedStartupPolicyControl> {
        None
    }
    /// Delete a persisted provider identity and all Pods without requiring a live process.
    async fn teardown_retained_runtime(&self, _handle: &RuntimeHandle) -> Result<()> {
        Err(unsupported("retained runtime deletion is unavailable"))
    }
    fn runtime_retirement(&self) -> Option<&dyn crate::RuntimeRetirement> {
        None
    }
    /// Resume the same provider object with a reserved generation and admitted service scope.
    async fn resume_runtime(
        &self,
        _request: &RuntimeAdoptionRequest,
        _next: &RuntimeProvisionRequest,
    ) -> Result<RuntimeHandle> {
        Err(unsupported("runtime resumption is unavailable"))
    }
    /// Explicitly replace only the image of an idle, suspended native runtime.
    /// The successor pins its image and retains the original provider and home.
    async fn upgrade_runtime(
        &self,
        _request: &RuntimeAdoptionRequest,
        _next: &RuntimeProvisionRequest,
    ) -> Result<RuntimeHandle> {
        Err(unsupported("native runtime upgrades are unavailable"))
    }
    /// Exactly one creation dispatch; failures cannot be upgraded by name-only recovery.
    async fn provision_runtime_receipted(
        &self,
        _request: &RuntimeProvisionRequest,
        _operation_id: &str,
    ) -> Result<crate::RuntimeProvisionReceipt> {
        Err(refusals::provision_receipts())
    }
    async fn supports_journaled_create(
        &self,
        _request: &crate::RuntimeProvisionRequest,
    ) -> Result<bool> {
        Ok(false)
    }
    /// Close an already-dispatched Create only after exact provider finality.
    async fn finalize_create_allocation(
        &self,
        _rollback: &crate::create_allocation::CreateAllocationRollback,
        _journal: &dyn crate::create_allocation::AllocationRollbackJournal,
    ) -> Result<Option<crate::create_allocation::CreateAllocationFinality>> {
        Ok(None)
    }
    /// Delete only the original incarnation and return actual provider effect receipts.
    async fn finalize_runtime(
        &self,
        _original: &crate::RuntimeProvisionReceipt,
        _operation_id: &str,
    ) -> Result<crate::RuntimeFinalityReceipt> {
        Err(unsupported("exact provider finality is unavailable"))
    }
    /// Read the current process incarnation only for a verified persistent home.
    async fn runtime_status(&self, _handle: &RuntimeHandle) -> Result<crate::RuntimeStatus> {
        Err(unsupported("persistent runtime status is not supported"))
    }
    async fn prepared_agent_status(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::PreparedAgentStatusRequest,
    ) -> Result<crate::PreparedAgentStatus> {
        Err(unsupported("prepared agent status is not supported"))
    }
    /// Provision an exact non-zero runtime generation.
    async fn provision_runtime(&self, request: &RuntimeProvisionRequest) -> Result<RuntimeHandle> {
        runtime_provision::provision(self, request).await
    }
    /// Optional exact termination evidence. Queried only after runtime loss is confirmed.
    async fn runtime_termination(
        &self,
        _handle: &RuntimeHandle,
    ) -> Result<Option<crate::RuntimeTermination>> {
        Ok(None)
    }
    /// Observe the complete provider inventory or refuse the whole result.
    async fn runtime_inventory(&self) -> Result<Vec<RuntimeObservation>> {
        Err(unsupported("runtime inventory is not supported"))
    }
    /// Return false only after an authoritative read confirms absence across every route.
    /// Incomplete reads and unsupported routes must return an error.
    async fn runtime_exists_for_sandbox(&self, _sandbox_id: &str) -> Result<bool> {
        Err(unsupported("runtime existence lookup is not supported"))
    }
    /// Attach local runtime state only after proving one exact provider row.
    async fn adopt_runtime(
        &self,
        _request: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeObservation>> {
        Err(unsupported("runtime adoption is not supported"))
    }
    /// Collect adoption and process status within one call. Implementations may
    /// share fresh predicates inside this call; effects still obtain fresh fences.
    /// Validate a retained provider binding without allocating or assigning a runtime.
    async fn hydrate_retained_runtime(
        &self,
        _: &RuntimeAdoptionRequest,
        _: Option<&str>,
        _: &dyn crate::RetainedRuntimeAuthority,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "retained runtime binding is unavailable".into(),
        ))
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<crate::RuntimeInspection>> {
        runtime_inspection::inspect(self, request).await
    }
    /// Optional independent read preparation; default adapters remain serial.
    async fn inspect_runtime_after(
        &self,
        request: &RuntimeAdoptionRequest,
        admission: &crate::InspectionAdmission,
    ) -> Result<Option<crate::RuntimeInspection>> {
        runtime_inspection::inspect_after(self, request, admission).await
    }
    /// Reclaim one exact provider observation without trusting a reused handle.
    async fn reclaim_runtime(&self, _observation: &RuntimeObservation) -> Result<()> {
        Err(unsupported("observed runtime reclamation is not supported"))
    }
    /// Publish an exact owner upload within the retained home, never an arbitrary path.
    async fn upload_agent_attachment(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::AgentAttachmentRequest,
        _content: Vec<u8>,
    ) -> Result<crate::AgentAttachmentReceipt> {
        Err(refusals::agent_attachments())
    }
    /// List one directory in the retained runtime home. Paths are relative to
    /// that home and are validated by the runtime supervisor.
    async fn list_agent_files(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::AgentFileListRequest,
    ) -> Result<crate::AgentFileListReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }
    async fn read_agent_file(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::AgentFileReadRequest,
    ) -> Result<crate::AgentFileReadReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }
    async fn write_agent_file(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::AgentFileWriteRequest,
    ) -> Result<crate::AgentFileWriteReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }
    async fn rename_agent_file(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::AgentFileRenameRequest,
    ) -> Result<crate::AgentFileRenameReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }
    async fn delete_agent_file(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::AgentFileDeleteRequest,
    ) -> Result<crate::AgentFileDeleteReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }

    // The caller supplies its recorded operation identity and current authority.
    async fn bootstrap_runtime(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::BootstrapRuntimeRequest,
    ) -> Result<v4::BootstrapRuntimeResponse> {
        Err(unsupported("runtime bootstrap is unavailable"))
    }

    async fn bootstrap_prepared_runtime(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::BootstrapPreparedRuntimeRequest,
    ) -> Result<v4::BootstrapPreparedRuntimeResponse> {
        Err(unsupported("prepared runtime bootstrap is unavailable"))
    }
    async fn initialize_workspace(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::InitializeWorkspaceRequest,
    ) -> Result<v4::InitializeWorkspaceResponse> {
        Err(unsupported("workspace initialization is unavailable"))
    }
    async fn remove_workspace(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RemoveWorkspaceRequest,
    ) -> Result<v4::RemoveWorkspaceResponse> {
        Err(unsupported("workspace removal is unavailable"))
    }
    async fn read_open_agent_notice(
        &self,
        _handle: &RuntimeHandle,
        _request: &crate::wire::v4::ReadOpenAgentNoticeRequest,
    ) -> crate::Result<crate::wire::v4::ReadOpenAgentNoticeResponse> {
        Err(refusals::open_agent_notices())
    }
    async fn open_agent_complete(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::OpenAgentCompleteRequest,
    ) -> Result<v4::OpenAgentCompleteResponse> {
        Err(unsupported("complete agent open is unavailable"))
    }
    async fn purge_agent_slot(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::PurgeAgentSlotRequest,
    ) -> Result<v4::PurgeAgentSlotResponse> {
        Err(unsupported("agent slot purge is unavailable"))
    }
    async fn restore_and_reopen_batch(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RestoreAndReopenBatchRequest,
    ) -> Result<v4::RestoreAndReopenBatchResponse> {
        Err(unsupported("retained runtime reopen is unavailable"))
    }
    async fn prepare_agent_resources(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::PrepareAgentResourcesRequest,
    ) -> Result<v4::PrepareAgentResourcesResponse> {
        Err(unsupported("prepared agent adoption is unavailable"))
    }

    /// Reopen the recorded conversation and verify that the runtime retained its identity.
    async fn restart_agent(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RestartAgentRequest,
    ) -> Result<v4::RestartAgentResponse> {
        Err(unsupported("retained agent restart is unavailable"))
    }

    /// Retain the slot's resources and require physical process-zero evidence.
    async fn stop_agent(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::StopAgentRequest,
    ) -> Result<v4::StopAgentResponse> {
        Err(unsupported("strict agent stop is unavailable"))
    }

    /// Replace credentials on the selected live receiver under lifecycle authority.
    async fn rotate_credential(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RotateCredentialRequest,
    ) -> Result<v4::RotateCredentialResponse> {
        Err(unsupported("live credential rotation is unavailable"))
    }

    /// Stage verified public skill bytes before user credential binding.
    async fn cache_skill_archive(
        &self,
        _handle: &RuntimeHandle,
        _archive: &crate::SkillArchive,
    ) -> Result<()> {
        Err(unsupported("skill archive preparation is unavailable"))
    }
    async fn install_skill(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::InstallSkillRequest,
    ) -> Result<v4::InstallSkillResponse> {
        Err(unsupported("live skill installation is unavailable"))
    }
    /// Reattach only a retained native process with independent state/output proof.
    /// No ordinary reconnect, launch, input or settings fallback is permitted.
    async fn reconnect_agent_for_capacity_recovery(
        &self,
        request: &crate::agent_capacity_recovery::CapacityRecoveryRequest,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::agent_capacity_recovery::CapacityRecoveryResult<
        crate::agent_capacity_recovery::CapacityRecoveryConnection,
    > {
        refusals::capacity_recovery(request, updates)
    }

    /// Attach to the recorded conversation after its fenced open or reopen.
    /// Transport recovery preserves the existing process and output cursor.
    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_settings: crate::RetainedAgentSettings,
        conversation_id: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel>;

    /// Reattach an already admitted native prompt without submitting it again.
    #[allow(clippy::too_many_arguments)]
    async fn reconnect_agent_with_prompt(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_settings: crate::RetainedAgentSettings,
        conversation_id: &str,
        _recovered_prompt: Option<crate::PromptIdentity>,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        self.reconnect_agent(
            handle,
            authority_fence,
            request,
            retained_settings,
            conversation_id,
            updates,
        )
        .await
    }

    /// Reattach only to replay one already admitted idle context operation.
    /// The caller must complete that operation before publishing the input.
    #[allow(clippy::too_many_arguments)]
    async fn reconnect_agent_with_context(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_settings: crate::RetainedAgentSettings,
        conversation_id: &str,
        operation_sequence: u64,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        require_admitted_context(operation_sequence)?;
        self.reconnect_agent(
            handle,
            authority_fence,
            request,
            retained_settings,
            conversation_id,
            updates,
        )
        .await
    }

    /// Export the agent-sandbox-owned session JSONL for one admitted Agent.
    /// Implementations preserve the runtime's bounded NDJSON payload.
    async fn export_agent_history(
        &self,
        _handle: &RuntimeHandle,
        _agent: &AgentSlot,
    ) -> Result<Vec<u8>> {
        Err(unsupported("agent history export is not supported"))
    }

    /// Exclusions for offline provider snapshot export, relative to the retained home.
    /// Callers supply every retained agent slot, including terminal agents.
    fn checkpoint_exclusions(&self, _agents: &[AgentSlot]) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    async fn resources(&self, handle: &RuntimeHandle) -> Result<ResourceReading>;

    async fn teardown(&self, handle: &RuntimeHandle) -> Result<()>;
}
