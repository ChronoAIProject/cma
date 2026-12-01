use super::*;
use crate::{
    desktop_ownership::DesktopOwnedRuntime, stale_turn::StaleTurnProducer, Result,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};

#[async_trait::async_trait]
impl SandboxAdapter for CodexAdapter {
    fn stale_turn_producer(&self, handle: &RuntimeHandle) -> Option<&dyn StaleTurnProducer> {
        self.hosted.stale_turn_producer(handle)
    }
    fn retained_startup_policy(&self) -> Option<&dyn crate::RetainedStartupPolicyControl> {
        self.hosted.retained_startup_policy()
    }
    fn startup_binding_headroom(&self, handles: &[RuntimeHandle]) -> Option<usize> {
        self.hosted.startup_binding_headroom(handles)
    }
    fn desktop_ownership(&self, handle: &RuntimeHandle) -> Option<&dyn DesktopOwnedRuntime> {
        self.hosted.desktop_ownership(handle)
    }
    fn browser(&self) -> Option<&dyn crate::BrowserAdapter> {
        Some(&self.hosted)
    }
    fn runtime_recovery(&self) -> Option<&dyn crate::RuntimeRecovery> {
        Some(self)
    }
    async fn list_agent_files(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileListRequest,
    ) -> Result<crate::AgentFileListReceipt> {
        self.list_agent_files_protected(handle, request).await
    }
    async fn read_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileReadRequest,
    ) -> Result<crate::AgentFileReadReceipt> {
        self.read_agent_file_protected(handle, request).await
    }
    async fn write_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileWriteRequest,
    ) -> Result<crate::AgentFileWriteReceipt> {
        self.write_agent_file_protected(handle, request).await
    }
    async fn rename_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileRenameRequest,
    ) -> Result<crate::AgentFileRenameReceipt> {
        self.rename_agent_file_protected(handle, request).await
    }
    async fn delete_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileDeleteRequest,
    ) -> Result<crate::AgentFileDeleteReceipt> {
        self.delete_agent_file_protected(handle, request).await
    }
    async fn upload_agent_attachment(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentAttachmentRequest,
        content: Vec<u8>,
    ) -> Result<crate::AgentAttachmentReceipt> {
        self.hosted
            .upload_agent_attachment(handle, request, content)
            .await
    }
    async fn reserve_home_request(
        &self,
        runtime: &RuntimeProvisionRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::HomeVolumeRequest> {
        self.hosted.reserve_home_request(runtime, home).await
    }
    fn verify_retained_home_route(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        self.hosted.verify_retained_home_route(handle, home)
    }
    fn native_pools(&self) -> Option<&dyn crate::agent_sandbox::NativePoolControl> {
        self.hosted.native_pools()
    }
    fn native_pools_for_home(
        &self,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<&dyn crate::agent_sandbox::NativePoolControl>> {
        self.hosted.native_pools_for_home(home)
    }
    async fn select_native_pool(
        &self,
        request: &RuntimeProvisionRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<crate::agent_sandbox::NativePoolBinding>> {
        self.hosted.select_native_pool(request, home).await
    }
    fn capabilities(&self) -> AdapterCapabilities {
        self.hosted.capabilities()
    }
    async fn open_desktop(&self, handle: &RuntimeHandle) -> Result<crate::DesktopConnectionHandle> {
        self.hosted.open_desktop(handle).await
    }
    fn home_volumes(&self) -> Option<&dyn crate::HomeVolumeStore> {
        self.hosted.home_volumes()
    }
    async fn set_runtime_deadline(
        &self,
        request: &RuntimeAdoptionRequest,
        until: u64,
    ) -> Result<()> {
        self.hosted.set_runtime_deadline(request, until).await
    }
    async fn provision(&self, spec: &SandboxSpec) -> Result<RuntimeHandle> {
        self.hosted.provision(spec).await
    }
    async fn teardown_retained_runtime(&self, handle: &RuntimeHandle) -> Result<()> {
        self.hosted.teardown_retained_runtime(handle).await
    }
    fn runtime_retirement(&self) -> Option<&dyn crate::RuntimeRetirement> {
        Some(&self.hosted)
    }
    async fn suspend_runtime(&self, request: &RuntimeAdoptionRequest) -> Result<()> {
        self.hosted.suspend_runtime(request).await
    }
    async fn verify_suspended_runtime(&self, request: &RuntimeAdoptionRequest) -> Result<()> {
        self.hosted.verify_suspended_runtime(request).await
    }
    async fn prepare_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        self.hosted
            .prepare_runtime_transition(request, operation_id, action)
            .await
    }
    async fn suspend_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        self.hosted
            .suspend_runtime_with_permit(request, permit)
            .await
    }
    async fn resume_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<RuntimeHandle> {
        self.hosted
            .resume_runtime_with_permit(request, next, permit)
            .await
    }
    async fn fence_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        self.hosted.fence_runtime_transition(request, permit).await
    }
    async fn resume_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
    ) -> Result<RuntimeHandle> {
        self.hosted.resume_runtime(request, next).await
    }
    async fn upgrade_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
    ) -> Result<RuntimeHandle> {
        self.hosted.upgrade_runtime(request, next).await
    }
    async fn runtime_status(&self, handle: &RuntimeHandle) -> Result<crate::RuntimeStatus> {
        self.hosted.runtime_status(handle).await
    }
    async fn provision_runtime(&self, request: &RuntimeProvisionRequest) -> Result<RuntimeHandle> {
        self.hosted.provision_runtime(request).await
    }
    async fn provision_runtime_receipted(
        &self,
        request: &RuntimeProvisionRequest,
        operation_id: &str,
    ) -> Result<crate::RuntimeProvisionReceipt> {
        self.hosted
            .provision_runtime_receipted(request, operation_id)
            .await
    }
    async fn finalize_runtime(
        &self,
        original: &crate::RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> Result<crate::RuntimeFinalityReceipt> {
        self.hosted.finalize_runtime(original, operation_id).await
    }
    async fn runtime_termination(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<crate::RuntimeTermination>> {
        self.hosted.runtime_termination(handle).await
    }
    async fn runtime_inventory(&self) -> Result<Vec<RuntimeObservation>> {
        self.hosted.runtime_inventory().await
    }
    async fn runtime_exists_for_sandbox(&self, sandbox_id: &str) -> Result<bool> {
        self.hosted.runtime_exists_for_sandbox(sandbox_id).await
    }
    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<crate::RuntimeInspection>> {
        self.hosted.inspect_runtime(request).await
    }
    async fn inspect_runtime_after(
        &self,
        request: &RuntimeAdoptionRequest,
        admission: &crate::InspectionAdmission,
    ) -> Result<Option<crate::RuntimeInspection>> {
        self.hosted.inspect_runtime_after(request, admission).await
    }
    async fn adopt_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeObservation>> {
        self.hosted.adopt_runtime(request).await
    }
    async fn reclaim_runtime(&self, observation: &RuntimeObservation) -> Result<()> {
        self.hosted.reclaim_runtime(observation).await
    }
    async fn bootstrap_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &v4::BootstrapRuntimeRequest,
    ) -> Result<v4::BootstrapRuntimeResponse> {
        SandboxAdapter::bootstrap_runtime(&self.hosted, handle, request).await
    }
    async fn bootstrap_prepared_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &v4::BootstrapPreparedRuntimeRequest,
    ) -> Result<v4::BootstrapPreparedRuntimeResponse> {
        self.hosted
            .bootstrap_prepared_runtime(handle, request)
            .await
    }
    async fn initialize_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &v4::InitializeWorkspaceRequest,
    ) -> Result<v4::InitializeWorkspaceResponse> {
        SandboxAdapter::initialize_workspace(&self.hosted, handle, request).await
    }
    async fn remove_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RemoveWorkspaceRequest,
    ) -> Result<v4::RemoveWorkspaceResponse> {
        SandboxAdapter::remove_workspace(&self.hosted, handle, request).await
    }
    async fn open_agent_complete(
        &self,
        handle: &RuntimeHandle,
        request: &v4::OpenAgentCompleteRequest,
    ) -> Result<v4::OpenAgentCompleteResponse> {
        SandboxAdapter::open_agent_complete(&self.hosted, handle, request).await
    }
    async fn purge_agent_slot(
        &self,
        handle: &RuntimeHandle,
        request: &v4::PurgeAgentSlotRequest,
    ) -> Result<v4::PurgeAgentSlotResponse> {
        SandboxAdapter::purge_agent_slot(&self.hosted, handle, request).await
    }
    async fn restore_and_reopen_batch(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RestoreAndReopenBatchRequest,
    ) -> Result<v4::RestoreAndReopenBatchResponse> {
        SandboxAdapter::restore_and_reopen_batch(&self.hosted, handle, request).await
    }
    async fn prepare_agent_resources(
        &self,
        handle: &RuntimeHandle,
        request: &v4::PrepareAgentResourcesRequest,
    ) -> Result<v4::PrepareAgentResourcesResponse> {
        checked_prepared_adoption(
            request,
            SandboxAdapter::prepare_agent_resources(&self.hosted, handle, request),
        )
        .await
    }

    async fn restart_agent(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RestartAgentRequest,
    ) -> Result<v4::RestartAgentResponse> {
        let response = SandboxAdapter::restart_agent(&self.hosted, handle, request).await?;
        let original = &request.request.agent;
        if response.authority_fence != request.authority_fence
            || response.receipt.rt_op_id != request.request.rt_op_id
            || response.receipt.reopened.agent_id != original.agent_id
            || response.receipt.reopened.conversation_id != original.conversation_id
        {
            return Err(crate::AdapterError::Rejected(
                "runtime returned mismatched Agent restart evidence".into(),
            ));
        }
        Ok(response)
    }

    async fn stop_agent(
        &self,
        handle: &RuntimeHandle,
        request: &v4::StopAgentRequest,
    ) -> Result<v4::StopAgentResponse> {
        let response = SandboxAdapter::stop_agent(&self.hosted, handle, request).await?;
        if response.authority_fence != request.authority_fence
            || response.receipt.rt_op_id != request.request.rt_op_id
            || response.receipt.slot != request.request.slot
            || response.receipt.live_processes != 0
        {
            return Err(crate::AdapterError::Rejected(
                "runtime did not prove process-zero for the requested Agent".into(),
            ));
        }
        Ok(response)
    }
    async fn rotate_credential(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RotateCredentialRequest,
    ) -> Result<v4::RotateCredentialResponse> {
        SandboxAdapter::rotate_credential(&self.hosted, handle, request).await
    }

    async fn cache_skill_archive(
        &self,
        handle: &RuntimeHandle,
        archive: &crate::SkillArchive,
    ) -> Result<()> {
        self.hosted.cache_skill_archive(handle, archive).await
    }

    async fn install_skill(
        &self,
        handle: &RuntimeHandle,
        request: &v4::InstallSkillRequest,
    ) -> Result<v4::InstallSkillResponse> {
        SandboxAdapter::install_skill(&self.hosted, handle, request).await
    }

    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        conversation_id: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        self.hosted
            .reconnect_agent(handle, authority_fence, request, conversation_id, updates)
            .await
    }

    async fn reconnect_agent_for_capacity_recovery(
        &self,
        request: &crate::agent_capacity_recovery::CapacityRecoveryRequest,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::agent_capacity_recovery::CapacityRecoveryResult<
        crate::agent_capacity_recovery::CapacityRecoveryConnection,
    > {
        self.hosted
            .reconnect_agent_for_capacity_recovery(request, updates)
            .await
    }

    async fn reconnect_agent_with_prompt(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        conversation_id: &str,
        recovered_prompt: Option<crate::PromptIdentity>,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        self.hosted
            .reconnect_agent_with_prompt(
                handle,
                authority_fence,
                request,
                conversation_id,
                recovered_prompt,
                updates,
            )
            .await
    }

    async fn reconnect_agent_with_context(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        conversation_id: &str,
        operation_sequence: u64,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        self.hosted
            .reconnect_agent_with_context(
                handle,
                authority_fence,
                request,
                conversation_id,
                operation_sequence,
                updates,
            )
            .await
    }

    async fn export_agent_history(
        &self,
        handle: &RuntimeHandle,
        agent: &AgentSlot,
    ) -> Result<Vec<u8>> {
        self.hosted.export_agent_history(handle, agent).await
    }

    fn checkpoint_exclusions(&self, agents: &[AgentSlot]) -> Result<Vec<String>> {
        home::checkpoint_exclusions(agents)
    }

    async fn resources(&self, handle: &RuntimeHandle) -> Result<ResourceReading> {
        self.hosted.resources(handle).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> Result<()> {
        self.hosted.teardown(handle).await
    }
}

async fn checked_prepared_adoption(
    request: &v4::PrepareAgentResourcesRequest,
    effect: impl std::future::Future<Output = Result<v4::PrepareAgentResourcesResponse>>,
) -> Result<v4::PrepareAgentResourcesResponse> {
    let payload = &request.request;
    let plan = &payload.resources;
    let component = |value: &str| {
        crate::provider_finality::identifier(value)
            && matches!(
                std::path::Path::new(value).components().next(),
                Some(std::path::Component::Normal(part)) if part == value
            )
    };
    if request.authority_fence == 0
        || !crate::provider_finality::digest(&payload.rt_op_id)
        || !component(plan.agent_id.as_str())
        || !component(&plan.worktree.workspace)
        || !component(&plan.worktree.name)
    {
        return Err(crate::AdapterError::Rejected(
            "prepared Agent adoption requires an exact operation and resource identity".into(),
        ));
    }

    let response = effect.await?;
    let resources = &response.receipt.resources;
    let home = home::expected_home(&plan.agent_id);
    let worktree = format!(
        "{}/{}/.worktrees/{}",
        crate::DEFAULT_HOME_DIRECTORY,
        plan.worktree.workspace,
        plan.worktree.name
    );
    if response.authority_fence != request.authority_fence
        || response.receipt.rt_op_id != payload.rt_op_id
        || response.receipt.conversation_id != payload.conversation_id
        || response.receipt.output_stream_id.is_nil()
        || resources.agent_id != plan.agent_id
        || resources.home != home
        || resources.worktree_path != worktree
        || !matches_worktree_branch(&plan.worktree.name, &resources.branch)
        || !matches!(resources.base_commit.len(), 40 | 64)
        || !is_lower_hex(&resources.base_commit)
    {
        return Err(crate::AdapterError::Rejected(
            "runtime returned mismatched prepared Agent adoption evidence".into(),
        ));
    }
    Ok(response)
}
