use super::*;

#[async_trait::async_trait]
impl SandboxAdapter<crate::ConcreteSandboxAdapterTypes> for HostedAdapter {
    fn stale_turn_producer(&self, handle: &RuntimeHandle) -> Option<&dyn StaleTurnProducer> {
        self.backend.stale_turn_producer(handle)
    }
    async fn read_sandbox_owner_watermark(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
        self.backend
            .read_sandbox_owner_watermark(handle, receiver)
            .await
    }

    async fn prepare_revive_receiver(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<Option<Box<dyn crate::PreparedReviveScope>>> {
        self.backend.prepare_revive_receiver(handle, receiver).await
    }

    async fn challenge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge> {
        self.backend
            .challenge_sandbox_owner(handle, owner, startup_receiver)
            .await
    }

    async fn confirm_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement> {
        self.backend
            .confirm_sandbox_owner(handle, confirmation)
            .await
    }

    fn startup_binding_headroom(&self, handles: &[RuntimeHandle]) -> Option<usize> {
        self.backend.startup_binding_headroom(handles)
    }
    fn desktop_ownership(&self, handle: &RuntimeHandle) -> Option<&dyn DesktopOwnedRuntime> {
        self.backend.desktop_ownership(handle)
    }
    fn browser(&self) -> Option<&dyn crate::BrowserAdapter> {
        Some(self)
    }
    async fn open_desktop(&self, handle: &RuntimeHandle) -> Result<DesktopConnectionHandle> {
        self.open_desktop(handle).await
    }

    async fn upload_agent_attachment(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentAttachmentRequest,
        content: Vec<u8>,
    ) -> Result<crate::AgentAttachmentReceipt> {
        use crate::attachment_upload::{
            upload_attachment, AttachmentRuntime, AttachmentUploadRefusal,
        };

        upload_attachment(
            request,
            content,
            async {
                let state = self.known_state(handle).await?;
                Ok(AttachmentRuntime {
                    sandbox_id: state.provision.sandbox_id,
                    generation: state.provision.generation,
                    home: state.home_volume.map(|home| {
                        let mode = home.request.policy.mode;
                        (home, mode)
                    }),
                })
            },
            || self.inspect_runtime_status(handle),
            |frame| self.exchange(handle, frame),
            |home| async move { self.verify_home(&home).await },
            |refusal| match refusal {
                AttachmentUploadRefusal::Unsupported => AdapterError::Unsupported(
                    "agent attachments require a current runtime with the complete persistent home"
                        .into(),
                ),
                AttachmentUploadRefusal::RuntimeChanged => {
                    AdapterError::Rejected("attachment runtime identity changed".into())
                }
                AttachmentUploadRefusal::ProcessChanged => {
                    AdapterError::Rejected("attachment runtime is not the admitted process".into())
                }
                AttachmentUploadRefusal::UnexpectedReply => {
                    AdapterError::unexpected_reply("upload agent attachment")
                }
            },
        )
        .await
    }
    async fn list_agent_files(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileListRequest,
    ) -> Result<crate::AgentFileListReceipt> {
        self.list_files(handle, request).await
    }
    async fn read_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileReadRequest,
    ) -> Result<crate::AgentFileReadReceipt> {
        self.read_file(handle, request).await
    }
    async fn write_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileWriteRequest,
    ) -> Result<crate::AgentFileWriteReceipt> {
        self.write_file(handle, request).await
    }

    async fn rename_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileRenameRequest,
    ) -> Result<crate::AgentFileRenameReceipt> {
        self.rename_file(handle, request).await
    }
    async fn delete_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileDeleteRequest,
    ) -> Result<crate::AgentFileDeleteReceipt> {
        self.delete_file(handle, request).await
    }
    async fn reserve_home_request(
        &self,
        runtime: &RuntimeProvisionRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::HomeVolumeRequest> {
        let rendered = self.deployment.render_request(runtime)?;
        self.backend.reserve_home_request(&rendered, home).await
    }
    fn verify_retained_home_route(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        self.backend.verify_retained_home_route(handle, home)
    }
    fn native_pools(&self) -> Option<&dyn crate::agent_sandbox::native::NativePoolControl> {
        self.backend.native_pools()
    }
    fn native_pools_for_home(
        &self,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<&dyn crate::agent_sandbox::native::NativePoolControl>> {
        self.backend.native_pools_for_home(home)
    }
    async fn select_native_pool(
        &self,
        request: &RuntimeProvisionRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<crate::agent_sandbox::native::NativePoolBinding>> {
        self.select_native_pool_request(request, home).await
    }
    fn capabilities(&self) -> AdapterCapabilities {
        self.deployment.capabilities()
    }

    fn home_volumes(&self) -> Option<&dyn crate::HomeVolumeStore> {
        self.home_volumes.as_deref()
    }

    async fn set_runtime_deadline(
        &self,
        request: &RuntimeAdoptionRequest,
        until: u64,
    ) -> Result<()> {
        self.deadline_exact(request, until).await
    }

    async fn provision(&self, spec: &SandboxSpec) -> Result<RuntimeHandle> {
        self.provision_exact(spec, 1, None).await
    }

    async fn provision_runtime_receipted(
        &self,
        request: &RuntimeProvisionRequest,
        operation_id: &str,
    ) -> Result<crate::RuntimeProvisionReceipt> {
        self.provision_receipted_exact(request, operation_id).await
    }

    async fn supports_journaled_create(
        &self,
        request: &crate::RuntimeProvisionRequest,
    ) -> Result<bool> {
        let rendered = self.deployment.render_request(request)?;
        self.backend.supports_journaled_create(&rendered).await
    }
    async fn finalize_create_allocation<'j>(
        &self,
        rollback: &crate::create_allocation::CreateAllocationRollback,
        journal: &'j (dyn crate::create_allocation::AllocationRollbackJournal + 'j),
    ) -> Result<Option<crate::create_allocation::CreateAllocationFinality>> {
        self.backend
            .finalize_create_allocation(rollback, journal)
            .await
    }
    async fn finalize_runtime(
        &self,
        original: &crate::RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> Result<crate::RuntimeFinalityReceipt> {
        self.finalize_runtime_exact(original, operation_id).await
    }

    async fn teardown_retained_runtime(&self, handle: &RuntimeHandle) -> Result<()> {
        self.teardown_retained_exact(handle).await
    }
    fn runtime_retirement(&self) -> Option<&dyn crate::RuntimeRetirement<crate::ConcreteSandboxAdapterTypes>> {
        Some(self)
    }
    async fn suspend_runtime(&self, request: &RuntimeAdoptionRequest) -> Result<()> {
        self.suspend_exact(request, false).await
    }
    async fn verify_suspended_runtime(&self, request: &RuntimeAdoptionRequest) -> Result<()> {
        self.suspend_exact(request, true).await
    }
    async fn prepare_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        self.prepare_transition_exact(request, operation_id, action)
            .await
    }
    async fn suspend_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        self.suspend_with_permit_exact(request, permit).await
    }
    async fn resume_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        successor: &RuntimeProvisionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<RuntimeHandle> {
        self.resume_with_permit_exact(request, successor, permit)
            .await
    }
    async fn fence_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        self.fence_transition_exact(request, permit).await
    }
    fn retained_startup_policy(&self) -> Option<&dyn crate::RetainedStartupPolicyControl<crate::ConcreteSandboxAdapterTypes>> {
        Some(self)
    }
    async fn resume_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
    ) -> Result<RuntimeHandle> {
        self.resume_exact(request, next).await
    }
    async fn upgrade_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
    ) -> Result<RuntimeHandle> {
        self.upgrade_exact(request, next).await
    }
    async fn hydrate_retained_runtime(
        &self,
        adoption: &RuntimeAdoptionRequest,
        boot_id: Option<&str>,
        authority: &dyn crate::RetainedRuntimeAuthority,
    ) -> Result<()> {
        let home =
            adoption.spec.home_volume.as_deref().ok_or_else(|| {
                AdapterError::Rejected("retained native runtime has no Home".into())
            })?;
        home.validate_for(&adoption.spec.sandbox_id)?;
        self.verify_adoption_home_route(adoption)?;
        let request = self
            .deployment
            .render_adoption(adoption, adoption.generation)?;
        self.publish_runtime_hydration(adoption, home, &request, boot_id, authority)
            .await
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<crate::RuntimeInspection>> {
        self.inspect_exact(request).await
    }
    async fn inspect_runtime_after(
        &self,
        request: &RuntimeAdoptionRequest,
        admission: &crate::InspectionAdmission,
    ) -> Result<Option<crate::RuntimeInspection>> {
        self.inspect_exact_after(request, admission).await
    }

    async fn runtime_status(&self, handle: &RuntimeHandle) -> Result<crate::RuntimeStatus> {
        self.inspect_runtime_status(handle).await
    }
    async fn prepared_agent_status(
        &self,
        handle: &RuntimeHandle,
        request: &crate::PreparedAgentStatusRequest,
    ) -> Result<crate::PreparedAgentStatus> {
        self.inspect_prepared_agent_status(handle, request).await
    }
    async fn provision_runtime(&self, request: &RuntimeProvisionRequest) -> Result<RuntimeHandle> {
        if !crate::create_allocation::create_dispatch_active()
        {
            return self
                .provision_exact(
                    &crate::hosted::live::deployment_request::released_spec(request),
                    request.generation,
                    request.funded_until,
                )
                .await;
        }
        let mut rendered = self.deployment.render_request(request)?;
        rendered.funded_until = request.funded_until;
        self.provision_rendered(&crate::hosted::live::deployment_request::released_spec(request), rendered)
            .await
    }
    async fn runtime_termination(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<crate::RuntimeTermination>> {
        self.backend.runtime_termination(handle).await
    }
    async fn runtime_inventory(&self) -> Result<Vec<RuntimeObservation>> {
        self.inventory_exact().await
    }

    async fn runtime_exists_for_sandbox(&self, sandbox_id: &str) -> Result<bool> {
        self.backend.runtime_exists_for_sandbox(sandbox_id).await
    }

    async fn adopt_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeObservation>> {
        self.adopt_exact(request).await
    }

    async fn reclaim_runtime(&self, observation: &RuntimeObservation) -> Result<()> {
        self.reclaim_exact(observation).await
    }

    async fn bootstrap_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &v4::BootstrapRuntimeRequest,
    ) -> Result<v4::BootstrapRuntimeResponse> {
        self.bootstrap_exact(handle, request).await
    }

    async fn restore_and_reopen_batch(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RestoreAndReopenBatchRequest,
    ) -> Result<v4::RestoreAndReopenBatchResponse> {
        self.reopen_batch_exact(handle, request).await
    }

    async fn rotate_credential(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RotateCredentialRequest,
    ) -> Result<v4::RotateCredentialResponse> {
        crate::credential_rotation::rotate_credential_exact(
            request,
            async {
                self.verify_mutation_target(handle, request)
                    .await
                    .map(|_| ())
            },
            || self.inspect_mutation_receiver(handle, request),
            || self.backend.rotate_credential(handle, request),
            |detail| crate::AdapterError::Unsupported(detail.into()),
            |detail| crate::AdapterError::Rejected(detail.into()),
        )
        .await
    }

    async fn bootstrap_prepared_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &v4::BootstrapPreparedRuntimeRequest,
    ) -> Result<v4::BootstrapPreparedRuntimeResponse> {
        self.bootstrap_prepared_exact(handle, request).await
    }

    async fn initialize_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &v4::InitializeWorkspaceRequest,
    ) -> Result<v4::InitializeWorkspaceResponse> {
        workspace::initialize(self, handle, request).await
    }

    async fn remove_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RemoveWorkspaceRequest,
    ) -> Result<v4::RemoveWorkspaceResponse> {
        workspace::remove(self, handle, request).await
    }

    async fn prepare_agent_resources(
        &self,
        handle: &RuntimeHandle,
        request: &v4::PrepareAgentResourcesRequest,
    ) -> Result<v4::PrepareAgentResourcesResponse> {
        agent_resources::prepare(self, handle, request).await
    }

    async fn read_open_agent_notice(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::v4::ReadOpenAgentNoticeRequest,
    ) -> crate::Result<crate::wire::v4::ReadOpenAgentNoticeResponse> {
        self.verify_mutation_target(handle, request).await?;
        self.backend.read_open_agent_notice(handle, request).await
    }

    async fn open_agent_complete(
        &self,
        handle: &RuntimeHandle,
        request: &v4::OpenAgentCompleteRequest,
    ) -> Result<v4::OpenAgentCompleteResponse> {
        agent::open_complete(self, handle, request).await
    }

    async fn restart_agent(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RestartAgentRequest,
    ) -> Result<v4::RestartAgentResponse> {
        agent::restart(self, handle, request).await
    }

    async fn purge_agent_slot(
        &self,
        handle: &RuntimeHandle,
        request: &v4::PurgeAgentSlotRequest,
    ) -> Result<v4::PurgeAgentSlotResponse> {
        agent::purge(self, handle, request).await
    }

    async fn stop_agent(
        &self,
        handle: &RuntimeHandle,
        request: &v4::StopAgentRequest,
    ) -> Result<v4::StopAgentResponse> {
        agent::stop(self, handle, request).await
    }

    async fn cache_skill_archive(
        &self,
        handle: &RuntimeHandle,
        archive: &crate::SkillArchive,
    ) -> Result<()> {
        archive.validate()?;
        let response = self
            .exchange(handle, RequestFrame::CacheSkillArchive(archive.clone()))
            .await?;
        Ok(
            crate::hosted_sandbox_methods::archive_receipt(
                &archive.sha256,
                response,
            )?,
        )
    }

    async fn install_skill(
        &self,
        handle: &RuntimeHandle,
        request: &v4::InstallSkillRequest,
    ) -> Result<v4::InstallSkillResponse> {
        agent::install_skill(self, handle, request).await
    }

    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_settings: crate::RetainedAgentSettings,
        conversation_id: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        let recovery = (conversation_id, None, None);
        agent::reconnect_agent(
            self,
            handle,
            authority_fence,
            request,
            retained_settings,
            recovery,
            updates,
        )
        .await
    }

    async fn reconnect_agent_for_capacity_recovery(
        &self,
        request: &crate::agent_capacity_recovery::CapacityRecoveryRequest,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::agent_capacity_recovery::CapacityRecoveryResult<
        crate::agent_capacity_recovery::CapacityRecoveryConnection,
    > {
        crate::hosted::live::capacity_recovery::reattach(
            self.backend
                .capacity_recovery_transport(&request.target.runtime),
            request,
            updates,
        )
        .await
    }

    async fn reconnect_agent_with_prompt(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_settings: crate::RetainedAgentSettings,
        conversation_id: &str,
        recovered_prompt: Option<crate::PromptIdentity>,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        agent::reconnect_agent(
            self,
            handle,
            authority_fence,
            request,
            retained_settings,
            (conversation_id, recovered_prompt, None),
            updates,
        )
        .await
    }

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
        agent::reconnect_agent(
            self,
            handle,
            authority_fence,
            request,
            retained_settings,
            (conversation_id, None, Some(operation_sequence)),
            updates,
        )
        .await
    }

    async fn export_agent_history(
        &self,
        handle: &RuntimeHandle,
        agent: &AgentSlot,
    ) -> Result<Vec<u8>> {
        self.backend.export_agent_history(handle, agent).await
    }

    async fn resources(&self, handle: &RuntimeHandle) -> Result<ResourceReading> {
        self.resources_exact(handle).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> Result<()> {
        self.teardown_exact(handle).await
    }
}
