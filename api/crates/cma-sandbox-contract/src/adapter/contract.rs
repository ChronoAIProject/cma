use super::*;

/// Drives the complete lifecycle of one sandbox and the agents inside it.
#[async_trait::async_trait]
pub trait SandboxAdapter<F: SandboxAdapterTypes>: Send + Sync {
    /// Advertise only for a qualified runtime producer seal.
    // formal: no decision — Return the original absent capability.
    fn stale_turn_producer(&self, _: &RuntimeHandle) -> Option<&F::StaleTurnProducer> {
        None
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn read_sandbox_owner_watermark(
        &self,
        _handle: &RuntimeHandle,
        _receiver: &v4::RuntimeIdentity,
    ) -> Result<SandboxOwnerWatermark> {
        Err(AdapterError::Unsupported(
            "Sandbox ownership watermark is unavailable".into(),
        ))
    }

    /// Reserve the two authenticated transport streams for an admitted Revive.
    /// Backends without an Exec transport use their ordinary receiver path.
    // formal: no decision — Return the original successful absence.
    async fn prepare_revive_receiver(
        &self,
        _handle: &RuntimeHandle,
        _receiver: &v4::RuntimeIdentity,
    ) -> Result<Option<Box<dyn PreparedReviveScope>>> {
        Ok(None)
    }

    // formal: no decision — Return the original fixed provider refusal.
    async fn challenge_sandbox_owner(
        &self,
        _handle: &RuntimeHandle,
        _owner: &SandboxTransportOwner,
    ) -> Result<SandboxOwnerChallenge> {
        Err(unsupported("Sandbox ownership exchange is unavailable"))
    }

    // formal: no decision — Return the original fixed provider refusal.
    async fn confirm_sandbox_owner(
        &self,
        _handle: &RuntimeHandle,
        _confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement> {
        Err(unsupported("Sandbox ownership exchange is unavailable"))
    }

    // formal: no decision — Return the original absent capability.
    fn browser(&self) -> Option<&F::Browser> {
        None
    }
    /// Optional provider proof and graceful recovery of unpublished runtimes.
    // formal: no decision — Return the original absent capability.
    fn runtime_recovery(&self) -> Option<&dyn RuntimeRecovery<F>> {
        None
    }
    /// Remaining cache entries for an exclusively owned startup batch; not a reservation.
    /// Unknown adapters retain serial initialization. No concurrent cache writers may run.
    // formal: no decision — Return the original absent capability.
    fn startup_binding_headroom(&self, _handles: &[RuntimeHandle]) -> Option<usize> {
        None
    }
    fn capabilities(&self) -> AdapterCapabilities;
    // formal: no decision — Return the original fixed provider refusal.
    async fn open_desktop(&self, _: &RuntimeHandle) -> Result<DesktopConnectionHandle> {
        Err(unsupported("runtime desktop is unavailable"))
    }
    // formal: no decision — Return the original absent capability.
    fn desktop_ownership(&self, _: &RuntimeHandle) -> Option<&dyn DesktopOwnedRuntime> {
        None
    }
    // formal: blocked — Forward the original exact desktop challenge. | Desktop receiver transport | Use the actual optional port and original runtime handle. | adapter_defaults::desktop_absence_keeps_the_original_refusal
    async fn desktop_ownership_challenge(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<DesktopOwnershipChallenge> {
        challenge(self.desktop_ownership(handle), handle).await
    }
    // formal: blocked — Forward the original owner and challenge through the selected desktop port. | Desktop receiver transport | Use the actual optional port and original handle, owner and challenge. | adapter_defaults::desktop_absence_keeps_the_original_refusal
    async fn open_desktop_owned(
        &self,
        handle: &RuntimeHandle,
        owner: &DesktopOwnership,
        challenge: &DesktopOwnershipChallenge,
    ) -> Result<DesktopConnectionHandle> {
        open(self.desktop_ownership(handle), handle, owner, challenge).await
    }
    /// Optional durable storage authority; absence must never fall back to an empty home.
    // formal: no decision — Return the original absent capability.
    fn home_volumes(&self) -> Option<&F::HomeStore> {
        None
    }
    /// Persist home authority before allocation; retain runtime and storage policy on retry.
    // formal: no decision — Copy the supplied Home request through the original default.
    async fn reserve_home_request(
        &self,
        _runtime: &RuntimeProvisionRequest<F>,
        home: &HomeVolumeRequest,
    ) -> Result<HomeVolumeRequest> {
        Ok(home.clone())
    }
    /// Verify retained home authority before provider operations that only take a handle.
    // formal: no decision — Return the original success without a provider effect.
    fn verify_retained_home_route(
        &self,
        _handle: &RuntimeHandle,
        _home: &HomeVolumeRequest,
    ) -> Result<()> {
        Ok(())
    }
    // formal: no decision — Return the original absent capability.
    fn native_pools(&self) -> Option<&F::NativePools> {
        None
    }
    /// Native Claims, Sandboxes, Pods and PVCs of any generation still attributed
    /// to these Sandboxes; unsupported without a native authority.
    // formal: blocked — Forward census only to the actual original pool port. | Provider census and asynchronous dispatch | Carry the original input set and return the original missing-port refusal. | adapter_defaults::optional_pool_port_preserves_the_original_census
    async fn native_sandbox_census(
        &self,
        sandbox_ids: &std::collections::BTreeSet<String>,
    ) -> Result<Vec<String>> {
        match self.native_pools() {
            Some(pools) => F::native_sandbox_census(pools, sandbox_ids).await,
            None => Err(unsupported("native Sandbox census is unavailable")),
        }
    }
    /// Resolve pool authority from the durable home before claim recovery or cleanup.
    // formal: no decision — Forward the original optional native pool port.
    fn native_pools_for_home(
        &self,
        _home: &HomeVolumeRequest,
    ) -> Result<Option<&F::NativePools>> {
        Ok(self.native_pools())
    }
    /// Select an eligible provider/pool before allocation; persist the returned binding.
    // formal: no decision — Return the original successful absence.
    async fn select_native_pool(
        &self,
        _request: &RuntimeProvisionRequest<F>,
        _home: &HomeVolumeRequest,
    ) -> Result<Option<F::NativePoolBinding>> {
        Ok(None)
    }
    /// Bound an adopted runtime to confirmed prepaid coverage. Unsupported
    /// providers must fail closed; callers cannot replace this with a timer.
    // formal: no decision — Return the original fixed provider refusal.
    async fn set_runtime_deadline(&self, _: &RuntimeAdoptionRequest<F>, _: u64) -> Result<()> {
        Err(unsupported("funded runtime deadlines are unavailable"))
    }
    async fn provision(&self, spec: &SandboxSpec<F>) -> Result<RuntimeHandle>;
    /// Stop the exact runtime Pod while retaining its provider object and volume.
    // formal: no decision — Return the original fixed provider refusal.
    async fn suspend_runtime(&self, _request: &RuntimeAdoptionRequest<F>) -> Result<()> {
        Err(unsupported("runtime suspension is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn verify_suspended_runtime(&self, _request: &RuntimeAdoptionRequest<F>) -> Result<()> {
        Err(unsupported("runtime suspension observation is unavailable"))
    }
    /// Capture the provider version before persisting dispatch authority.
    // formal: no decision — Return the original fixed provider refusal.
    async fn prepare_runtime_transition(
        &self,
        _request: &RuntimeAdoptionRequest<F>,
        _operation_id: &str,
        _action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        Err(unsupported("runtime transition permits are unavailable"))
    }
    /// Suspend the exact runtime using the recorded dispatch permit.
    // formal: no decision — Return the original fixed provider refusal.
    async fn suspend_runtime_with_permit(
        &self,
        _request: &RuntimeAdoptionRequest<F>,
        _permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        Err(unsupported("permitted runtime suspension is unavailable"))
    }
    /// Resume the exact runtime using the recorded dispatch permit.
    // formal: no decision — Return the original fixed provider refusal.
    async fn resume_runtime_with_permit(
        &self,
        _request: &RuntimeAdoptionRequest<F>,
        _next: &RuntimeProvisionRequest<F>,
        _permit: &RuntimeTransitionPermit,
    ) -> Result<RuntimeHandle> {
        Err(unsupported("permitted runtime resumption is unavailable"))
    }
    /// Invalidate the recorded provider version before checking physical state.
    // formal: no decision — Return the original fixed provider refusal.
    async fn fence_runtime_transition(
        &self,
        _request: &RuntimeAdoptionRequest<F>,
        _permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        Err(unsupported("runtime transition fencing is unavailable"))
    }
    /// Optional startup policy control for an admitted retained home.
    // formal: no decision — Return the original absent capability.
    fn retained_startup_policy(&self) -> Option<&dyn RetainedStartupPolicyControl<F>> {
        None
    }
    /// Delete a persisted provider identity and all Pods without requiring a live process.
    // formal: no decision — Return the original fixed provider refusal.
    async fn teardown_retained_runtime(&self, _handle: &RuntimeHandle) -> Result<()> {
        Err(unsupported("retained runtime deletion is unavailable"))
    }
    // formal: no decision — Return the original absent capability.
    fn runtime_retirement(&self) -> Option<&dyn RuntimeRetirement<F>> {
        None
    }
    /// Resume the same provider object with a reserved generation and admitted service scope.
    // formal: no decision — Return the original fixed provider refusal.
    async fn resume_runtime(
        &self,
        _request: &RuntimeAdoptionRequest<F>,
        _next: &RuntimeProvisionRequest<F>,
    ) -> Result<RuntimeHandle> {
        Err(unsupported("runtime resumption is unavailable"))
    }
    /// Explicitly replace only the image of an idle, suspended native runtime.
    /// The successor pins its image and retains the original provider and home.
    // formal: no decision — Return the original fixed provider refusal.
    async fn upgrade_runtime(
        &self,
        _request: &RuntimeAdoptionRequest<F>,
        _next: &RuntimeProvisionRequest<F>,
    ) -> Result<RuntimeHandle> {
        Err(unsupported("native runtime upgrades are unavailable"))
    }
    /// Exactly one creation dispatch; failures cannot be upgraded by name-only recovery.
    // formal: no decision — Return the original fixed provider refusal.
    async fn provision_runtime_receipted(
        &self,
        _request: &RuntimeProvisionRequest<F>,
        _operation_id: &str,
    ) -> Result<RuntimeProvisionReceipt> {
        Err(refusals::provision_receipts())
    }
    // formal: no decision — Return the original disabled capability.
    async fn supports_journaled_create(
        &self,
        _request: &RuntimeProvisionRequest<F>,
    ) -> Result<bool> {
        Ok(false)
    }
    /// Close an already-dispatched Create only after exact provider finality.
    // formal: no decision — Return the original successful absence.
    async fn finalize_create_allocation(
        &self,
        _rollback: &CreateAllocationRollback<F::AllocationClaim>,
        _journal: &F::AllocationRollbackJournal,
    ) -> Result<Option<F::AllocationFinality>> {
        Ok(None)
    }
    /// Delete only the original incarnation and return actual provider effect receipts.
    // formal: no decision — Return the original fixed provider refusal.
    async fn finalize_runtime(
        &self,
        _original: &RuntimeProvisionReceipt,
        _operation_id: &str,
    ) -> Result<RuntimeFinalityReceipt> {
        Err(unsupported("exact provider finality is unavailable"))
    }
    /// Read the current process incarnation only for a verified persistent home.
    // formal: no decision — Return the original fixed provider refusal.
    async fn runtime_status(&self, _handle: &RuntimeHandle) -> Result<RuntimeStatus> {
        Err(unsupported("persistent runtime status is not supported"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn prepared_agent_status(
        &self,
        _handle: &RuntimeHandle,
        _request: &PreparedAgentStatusRequest,
    ) -> Result<PreparedAgentStatus> {
        Err(unsupported("prepared agent status is not supported"))
    }
    /// Provision an exact non-zero runtime generation.
    // formal: core — Forward the original request to the checked default provisioning route. | adapter::default_rules::provision_route
    async fn provision_runtime(&self, request: &RuntimeProvisionRequest<F>) -> Result<RuntimeHandle> {
        runtime_provision::provision(self, request).await
    }
    /// Optional exact termination evidence. Queried only after runtime loss is confirmed.
    // formal: no decision — Return the original successful absence.
    async fn runtime_termination(
        &self,
        _handle: &RuntimeHandle,
    ) -> Result<Option<RuntimeTermination>> {
        Ok(None)
    }
    /// Observe the complete provider inventory or refuse the whole result.
    // formal: no decision — Return the original fixed provider refusal.
    async fn runtime_inventory(&self) -> Result<Vec<RuntimeObservation>> {
        Err(unsupported("runtime inventory is not supported"))
    }
    /// Return false only after an authoritative read confirms absence across every route.
    /// Incomplete reads and unsupported routes must return an error.
    // formal: no decision — Return the original fixed provider refusal.
    async fn runtime_exists_for_sandbox(&self, _sandbox_id: &str) -> Result<bool> {
        Err(unsupported("runtime existence lookup is not supported"))
    }
    /// Attach local runtime state only after proving one exact provider row.
    // formal: no decision — Return the original fixed provider refusal.
    async fn adopt_runtime(
        &self,
        _request: &RuntimeAdoptionRequest<F>,
    ) -> Result<Option<RuntimeObservation>> {
        Err(unsupported("runtime adoption is not supported"))
    }
    /// Collect adoption and process status within one call. Implementations may
    /// share fresh predicates inside this call; effects still obtain fresh fences.
    /// Validate a retained provider binding without allocating or assigning a runtime.
    // formal: no decision — Return the original fixed provider refusal.
    async fn hydrate_retained_runtime(
        &self,
        _: &RuntimeAdoptionRequest<F>,
        _: Option<&str>,
        _: &dyn RetainedRuntimeAuthority,
    ) -> Result<()> {
        Err(AdapterError::Unsupported(
            "retained runtime binding is unavailable".into(),
        ))
    }

    // formal: core — Forward the original request to the checked default inspection route. | adapter::default_rules::inspection_route
    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest<F>,
    ) -> Result<Option<RuntimeInspection>> {
        runtime_inspection::inspect(self, request).await
    }
    /// Optional independent read preparation; default adapters remain serial.
    // formal: blocked — Defer inspection until the actual original release. | Tokio watch admission and provider inspection | Preserve wait and then inspect order. | adapter_defaults::inspection_refuses_before_consulting_status
    async fn inspect_runtime_after(
        &self,
        request: &RuntimeAdoptionRequest<F>,
        admission: &InspectionAdmission,
    ) -> Result<Option<RuntimeInspection>> {
        runtime_inspection::inspect_after(self, request, admission).await
    }
    /// Reclaim one exact provider observation without trusting a reused handle.
    // formal: no decision — Return the original fixed provider refusal.
    async fn reclaim_runtime(&self, _observation: &RuntimeObservation) -> Result<()> {
        Err(unsupported("observed runtime reclamation is not supported"))
    }
    /// Publish an exact owner upload within the retained home, never an arbitrary path.
    // formal: no decision — Return the original fixed provider refusal.
    async fn upload_agent_attachment(
        &self,
        _handle: &RuntimeHandle,
        _request: &AgentAttachmentRequest,
        _content: Vec<u8>,
    ) -> Result<AgentAttachmentReceipt> {
        Err(refusals::agent_attachments())
    }
    /// List one directory in the retained runtime home. Paths are relative to
    /// that home and are validated by the runtime supervisor.
    // formal: no decision — Return the original fixed provider refusal.
    async fn list_agent_files(
        &self,
        _handle: &RuntimeHandle,
        _request: &AgentFileListRequest,
    ) -> Result<AgentFileListReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn read_agent_file(
        &self,
        _handle: &RuntimeHandle,
        _request: &AgentFileReadRequest,
    ) -> Result<AgentFileReadReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn write_agent_file(
        &self,
        _handle: &RuntimeHandle,
        _request: &AgentFileWriteRequest,
    ) -> Result<AgentFileWriteReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn rename_agent_file(
        &self,
        _handle: &RuntimeHandle,
        _request: &AgentFileRenameRequest,
    ) -> Result<AgentFileRenameReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn delete_agent_file(
        &self,
        _handle: &RuntimeHandle,
        _request: &AgentFileDeleteRequest,
    ) -> Result<AgentFileDeleteReceipt> {
        Err(unsupported("runtime filesystem access is unavailable"))
    }

    // The caller supplies its recorded operation identity and current authority.
    // formal: no decision — Return the original fixed provider refusal.
    async fn bootstrap_runtime(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::BootstrapRuntimeRequest,
    ) -> Result<v4::BootstrapRuntimeResponse> {
        Err(unsupported("runtime bootstrap is unavailable"))
    }

    // formal: no decision — Return the original fixed provider refusal.
    async fn bootstrap_prepared_runtime(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::BootstrapPreparedRuntimeRequest,
    ) -> Result<v4::BootstrapPreparedRuntimeResponse> {
        Err(unsupported("prepared runtime bootstrap is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn initialize_workspace(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::InitializeWorkspaceRequest,
    ) -> Result<v4::InitializeWorkspaceResponse> {
        Err(unsupported("workspace initialization is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn remove_workspace(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RemoveWorkspaceRequest,
    ) -> Result<v4::RemoveWorkspaceResponse> {
        Err(unsupported("workspace removal is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn read_open_agent_notice(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::ReadOpenAgentNoticeRequest,
    ) -> Result<v4::ReadOpenAgentNoticeResponse> {
        Err(refusals::open_agent_notices())
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn open_agent_complete(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::OpenAgentCompleteRequest,
    ) -> Result<v4::OpenAgentCompleteResponse> {
        Err(unsupported("complete agent open is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn purge_agent_slot(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::PurgeAgentSlotRequest,
    ) -> Result<v4::PurgeAgentSlotResponse> {
        Err(unsupported("agent slot purge is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn restore_and_reopen_batch(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RestoreAndReopenBatchRequest,
    ) -> Result<v4::RestoreAndReopenBatchResponse> {
        Err(unsupported("retained runtime reopen is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn prepare_agent_resources(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::PrepareAgentResourcesRequest,
    ) -> Result<v4::PrepareAgentResourcesResponse> {
        Err(unsupported("prepared agent adoption is unavailable"))
    }

    /// Reopen the recorded conversation and verify that the runtime retained its identity.
    // formal: no decision — Return the original fixed provider refusal.
    async fn restart_agent(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RestartAgentRequest,
    ) -> Result<v4::RestartAgentResponse> {
        Err(unsupported("retained agent restart is unavailable"))
    }

    /// Retain the slot's resources and require physical process-zero evidence.
    // formal: no decision — Return the original fixed provider refusal.
    async fn stop_agent(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::StopAgentRequest,
    ) -> Result<v4::StopAgentResponse> {
        Err(unsupported("strict agent stop is unavailable"))
    }

    /// Replace credentials on the selected live receiver under lifecycle authority.
    // formal: no decision — Return the original fixed provider refusal.
    async fn rotate_credential(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RotateCredentialRequest,
    ) -> Result<v4::RotateCredentialResponse> {
        Err(unsupported("live credential rotation is unavailable"))
    }

    /// Stage verified public skill bytes before user credential binding.
    // formal: no decision — Return the original fixed provider refusal.
    async fn cache_skill_archive(
        &self,
        _handle: &RuntimeHandle,
        _archive: &SkillArchive,
    ) -> Result<()> {
        Err(unsupported("skill archive preparation is unavailable"))
    }
    // formal: no decision — Return the original fixed provider refusal.
    async fn install_skill(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::InstallSkillRequest,
    ) -> Result<v4::InstallSkillResponse> {
        Err(unsupported("live skill installation is unavailable"))
    }
    /// Reattach only a retained native process with independent state/output proof.
    /// No ordinary reconnect, launch, input or settings fallback is permitted.
    // formal: core — Validate the original recovery request before returning unsupported. | cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryRequest::validate
    async fn reconnect_agent_for_capacity_recovery(
        &self,
        request: &CapacityRecoveryRequest,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> CapacityRecoveryResult<F::CapacityRecoveryConnection> {
        refusals::capacity_recovery::<F>(request, updates)
    }

    /// Attach to the recorded conversation after its fenced open or reopen.
    /// Transport recovery preserves the existing process and output cursor.
    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_permission: PermissionLevel,
        conversation_id: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel>;

    /// Reattach an already admitted native prompt without submitting it again.
    #[allow(clippy::too_many_arguments)]
    // formal: blocked — Reconnect using the original retained request. | Asynchronous provider reconnect | Forward the original transport and prompt-free reconnect arguments. | adapter_defaults::retained_context_needs_an_operation_sequence
    async fn reconnect_agent_with_prompt(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_permission: PermissionLevel,
        conversation_id: &str,
        _recovered_prompt: Option<PromptIdentity>,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        self.reconnect_agent(
            handle,
            authority_fence,
            request,
            retained_permission,
            conversation_id,
            updates,
        )
        .await
    }

    /// Reattach only to replay one already admitted idle context operation.
    /// The caller must complete that operation before publishing the input.
    #[allow(clippy::too_many_arguments)]
    // formal: core — Check the original retained sequence before forwarding the reconnect. | adapter::default_rules::retained_context_admitted
    async fn reconnect_agent_with_context(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_permission: PermissionLevel,
        conversation_id: &str,
        operation_sequence: u64,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        require_admitted_context(operation_sequence)?;
        self.reconnect_agent(
            handle,
            authority_fence,
            request,
            retained_permission,
            conversation_id,
            updates,
        )
        .await
    }

    /// Export the agent-sandbox-owned session JSONL for one admitted Agent.
    /// Implementations preserve the runtime's bounded NDJSON payload.
    // formal: no decision — Return the original fixed provider refusal.
    async fn export_agent_history(
        &self,
        _handle: &RuntimeHandle,
        _agent: &AgentSlot,
    ) -> Result<Vec<u8>> {
        Err(unsupported("agent history export is not supported"))
    }

    /// Exclusions for offline provider snapshot export, relative to the retained home.
    /// Callers supply every retained agent slot, including terminal agents.
    // formal: no decision — Return the original empty exclusion list.
    fn checkpoint_exclusions(&self, _agents: &[AgentSlot]) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    async fn resources(&self, handle: &RuntimeHandle) -> Result<ResourceReading>;

    async fn teardown(&self, handle: &RuntimeHandle) -> Result<()>;
}
