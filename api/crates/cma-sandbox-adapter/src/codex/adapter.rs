//! Implementation bound to the original Layer 3 caller types.

pub mod prepared_adoption;

#[doc(hidden)]
#[macro_export]
macro_rules! codex_hosted_adapter {
    () => {
use super::*;
use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner,
};
use crate::{
    desktop_ownership::DesktopOwnedRuntime, stale_turn::StaleTurnProducer, Result,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};

use $crate::{checked_prepared_adoption, codex_filesystem};
use $crate::hosted_backend_policy::{restart_receipt, stop_receipt, MutationStamp};

#[async_trait::async_trait]
impl SandboxAdapter<crate::ConcreteSandboxAdapterTypes> for CodexAdapter {
    // formal: blocked — Query the selected backend for the actual stale-turn handle. | Hosted Adapter trait object | Forward the exact returned optional producer. | codex_exposes_the_backend_stale_turn_producer_for_only_the_qualified_runtime
    fn stale_turn_producer(&self, handle: &RuntimeHandle) -> Option<&dyn StaleTurnProducer> {
        self.hosted.stale_turn_producer(handle)
    }
    // formal: no decision — Forward retained startup policy directly through the original Hosted Adapter interface.
    fn retained_startup_policy(&self) -> Option<&dyn crate::RetainedStartupPolicyControl<crate::ConcreteSandboxAdapterTypes>> {
        self.hosted.retained_startup_policy()
    }
    // formal: no decision — Forward read sandbox owner watermark directly through the original Hosted Adapter interface.
    async fn read_sandbox_owner_watermark(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
        self.hosted
            .read_sandbox_owner_watermark(handle, receiver)
            .await
    }

    // formal: no decision — Forward prepare revive receiver directly through the original Hosted Adapter interface.
    async fn prepare_revive_receiver(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<Option<Box<dyn crate::PreparedReviveScope>>> {
        self.hosted.prepare_revive_receiver(handle, receiver).await
    }

    // formal: no decision — Forward challenge sandbox owner directly through the original Hosted Adapter interface.
    async fn challenge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        owner: &SandboxTransportOwner,
        startup_receiver: bool,
    ) -> Result<SandboxOwnerChallenge> {
        self.hosted
            .challenge_sandbox_owner(handle, owner, startup_receiver)
            .await
    }

    // formal: no decision — Forward confirm sandbox owner directly through the original Hosted Adapter interface.
    async fn confirm_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement> {
        self.hosted
            .confirm_sandbox_owner(handle, confirmation)
            .await
    }

    // formal: no decision — Forward startup binding headroom directly through the original Hosted Adapter interface.
    fn startup_binding_headroom(&self, handles: &[RuntimeHandle]) -> Option<usize> {
        self.hosted.startup_binding_headroom(handles)
    }
    // formal: no decision — Forward desktop ownership directly through the original Hosted Adapter interface.
    fn desktop_ownership(&self, handle: &RuntimeHandle) -> Option<&dyn DesktopOwnedRuntime> {
        self.hosted.desktop_ownership(handle)
    }
    // formal: no decision — Borrow the original hosted browser implementation unconditionally.
    fn browser(&self) -> Option<&dyn crate::BrowserAdapter> {
        Some(&self.hosted)
    }
    // formal: no decision — Borrow the original Codex recovery implementation unconditionally.
    fn runtime_recovery(&self) -> Option<&dyn crate::RuntimeRecovery<crate::ConcreteSandboxAdapterTypes>> {
        Some(self)
    }
    // formal: blocked — Apply the original Codex protected paths before forwarding the exact request. | Hosted Adapter filesystem trait and provider I/O | Call codex_filesystem::protected_list on the actual request. | filesystem_operations_reach_hosted_authority_checks
    async fn list_agent_files(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileListRequest,
    ) -> Result<crate::AgentFileListReceipt> {
        let request = codex_filesystem::protected_list(request);
        self.hosted.list_agent_files(handle, &request).await
    }
    // formal: blocked — Apply the original Codex protected paths before forwarding the exact request. | Hosted Adapter filesystem trait and provider I/O | Call codex_filesystem::protected_read on the actual request. | filesystem_operations_reach_hosted_authority_checks
    async fn read_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileReadRequest,
    ) -> Result<crate::AgentFileReadReceipt> {
        let request = codex_filesystem::protected_read(request);
        self.hosted.read_agent_file(handle, &request).await
    }
    // formal: blocked — Apply the original Codex protected paths before forwarding the exact request. | Hosted Adapter filesystem trait and provider I/O | Call codex_filesystem::protected_write on the actual request. | filesystem_operations_reach_hosted_authority_checks
    async fn write_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileWriteRequest,
    ) -> Result<crate::AgentFileWriteReceipt> {
        let request = codex_filesystem::protected_write(request);
        self.hosted.write_agent_file(handle, &request).await
    }
    // formal: blocked — Apply the original Codex protected paths before forwarding the exact request. | Hosted Adapter filesystem trait and provider I/O | Call codex_filesystem::protected_rename on the actual request. | filesystem_operations_reach_hosted_authority_checks
    async fn rename_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileRenameRequest,
    ) -> Result<crate::AgentFileRenameReceipt> {
        let request = codex_filesystem::protected_rename(request);
        self.hosted.rename_agent_file(handle, &request).await
    }
    // formal: blocked — Apply the original Codex protected paths before forwarding the exact request. | Hosted Adapter filesystem trait and provider I/O | Call codex_filesystem::protected_delete on the actual request. | filesystem_operations_reach_hosted_authority_checks
    async fn delete_agent_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileDeleteRequest,
    ) -> Result<crate::AgentFileDeleteReceipt> {
        let request = codex_filesystem::protected_delete(request);
        self.hosted.delete_agent_file(handle, &request).await
    }
    // formal: blocked — Forward the exact retained Agent upload and bytes. | Hosted Adapter trait object and transport effects | Preserve the actual request and original owned content. | attachment_upload_reaches_the_hosted_authority_checks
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
    // formal: no decision — Forward reserve home request directly through the original Hosted Adapter interface.
    async fn reserve_home_request(
        &self,
        runtime: &RuntimeProvisionRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<crate::HomeVolumeRequest> {
        self.hosted.reserve_home_request(runtime, home).await
    }
    // formal: no decision — Forward verify retained home route directly through the original Hosted Adapter interface.
    fn verify_retained_home_route(
        &self,
        handle: &RuntimeHandle,
        home: &crate::HomeVolumeRequest,
    ) -> Result<()> {
        self.hosted.verify_retained_home_route(handle, home)
    }
    // formal: no decision — Forward native pools directly through the original Hosted Adapter interface.
    fn native_pools(&self) -> Option<&dyn crate::agent_sandbox::native::NativePoolControl> {
        self.hosted.native_pools()
    }
    // formal: no decision — Forward native pools for home directly through the original Hosted Adapter interface.
    fn native_pools_for_home(
        &self,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<&dyn crate::agent_sandbox::native::NativePoolControl>> {
        self.hosted.native_pools_for_home(home)
    }
    // formal: no decision — Forward select native pool directly through the original Hosted Adapter interface.
    async fn select_native_pool(
        &self,
        request: &RuntimeProvisionRequest,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<crate::agent_sandbox::native::NativePoolBinding>> {
        self.hosted.select_native_pool(request, home).await
    }
    // formal: no decision — Forward capabilities directly through the original Hosted Adapter interface.
    fn capabilities(&self) -> AdapterCapabilities {
        self.hosted.capabilities()
    }
    // formal: no decision — Forward open desktop directly through the original Hosted Adapter interface.
    async fn open_desktop(&self, handle: &RuntimeHandle) -> Result<crate::DesktopConnectionHandle> {
        self.hosted.open_desktop(handle).await
    }
    // formal: no decision — Forward home volumes directly through the original Hosted Adapter interface.
    fn home_volumes(&self) -> Option<&dyn crate::HomeVolumeStore> {
        self.hosted.home_volumes()
    }
    // formal: no decision — Forward set runtime deadline directly through the original Hosted Adapter interface.
    async fn set_runtime_deadline(
        &self,
        request: &RuntimeAdoptionRequest,
        until: u64,
    ) -> Result<()> {
        self.hosted.set_runtime_deadline(request, until).await
    }
    // formal: no decision — Forward provision directly through the original Hosted Adapter interface.
    async fn provision(&self, spec: &SandboxSpec) -> Result<RuntimeHandle> {
        self.hosted.provision(spec).await
    }
    // formal: no decision — Forward teardown retained runtime directly through the original Hosted Adapter interface.
    async fn teardown_retained_runtime(&self, handle: &RuntimeHandle) -> Result<()> {
        self.hosted.teardown_retained_runtime(handle).await
    }
    // formal: no decision — Borrow the original hosted retirement implementation unconditionally.
    fn runtime_retirement(&self) -> Option<&dyn crate::RuntimeRetirement<crate::ConcreteSandboxAdapterTypes>> {
        Some(&self.hosted)
    }
    // formal: no decision — Forward suspend runtime directly through the original Hosted Adapter interface.
    async fn suspend_runtime(&self, request: &RuntimeAdoptionRequest) -> Result<()> {
        self.hosted.suspend_runtime(request).await
    }
    // formal: no decision — Forward verify suspended runtime directly through the original Hosted Adapter interface.
    async fn verify_suspended_runtime(&self, request: &RuntimeAdoptionRequest) -> Result<()> {
        self.hosted.verify_suspended_runtime(request).await
    }
    // formal: no decision — Forward prepare runtime transition directly through the original Hosted Adapter interface.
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
    // formal: no decision — Forward suspend runtime with permit directly through the original Hosted Adapter interface.
    async fn suspend_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        self.hosted
            .suspend_runtime_with_permit(request, permit)
            .await
    }
    // formal: no decision — Forward resume runtime with permit directly through the original Hosted Adapter interface.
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
    // formal: no decision — Forward fence runtime transition directly through the original Hosted Adapter interface.
    async fn fence_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        self.hosted.fence_runtime_transition(request, permit).await
    }
    // formal: no decision — Forward resume runtime directly through the original Hosted Adapter interface.
    async fn resume_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
    ) -> Result<RuntimeHandle> {
        self.hosted.resume_runtime(request, next).await
    }
    // formal: no decision — Forward upgrade runtime directly through the original Hosted Adapter interface.
    async fn upgrade_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
    ) -> Result<RuntimeHandle> {
        self.hosted.upgrade_runtime(request, next).await
    }
    // formal: no decision — Forward runtime status directly through the original Hosted Adapter interface.
    async fn runtime_status(&self, handle: &RuntimeHandle) -> Result<crate::RuntimeStatus> {
        self.hosted.runtime_status(handle).await
    }
    // formal: no decision — Forward prepared agent status directly through the original Hosted Adapter interface.
    async fn prepared_agent_status(
        &self,
        handle: &RuntimeHandle,
        request: &crate::PreparedAgentStatusRequest,
    ) -> Result<crate::PreparedAgentStatus> {
        self.hosted.prepared_agent_status(handle, request).await
    }
    // formal: no decision — Forward provision runtime directly through the original Hosted Adapter interface.
    async fn provision_runtime(&self, request: &RuntimeProvisionRequest) -> Result<RuntimeHandle> {
        self.hosted.provision_runtime(request).await
    }
    // formal: no decision — Forward provision runtime receipted directly through the original Hosted Adapter interface.
    async fn provision_runtime_receipted(
        &self,
        request: &RuntimeProvisionRequest,
        operation_id: &str,
    ) -> Result<crate::RuntimeProvisionReceipt> {
        self.hosted
            .provision_runtime_receipted(request, operation_id)
            .await
    }
    // formal: no decision — Forward supports journaled create directly through the original Hosted Adapter interface.
    async fn supports_journaled_create(
        &self,
        request: &crate::RuntimeProvisionRequest,
    ) -> Result<bool> {
        self.hosted.supports_journaled_create(request).await
    }
    // formal: no decision — Forward finalize create allocation directly through the original Hosted Adapter interface.
    async fn finalize_create_allocation<'j>(
        &self,
        rollback: &crate::create_allocation::CreateAllocationRollback,
        journal: &'j (dyn crate::create_allocation::AllocationRollbackJournal + 'j),
    ) -> Result<Option<crate::create_allocation::CreateAllocationFinality>> {
        self.hosted
            .finalize_create_allocation(rollback, journal)
            .await
    }
    // formal: no decision — Forward finalize runtime directly through the original Hosted Adapter interface.
    async fn finalize_runtime(
        &self,
        original: &crate::RuntimeProvisionReceipt,
        operation_id: &str,
    ) -> Result<crate::RuntimeFinalityReceipt> {
        self.hosted.finalize_runtime(original, operation_id).await
    }
    // formal: blocked — Forward the exact termination observation and provider error. | Hosted Adapter trait object | Keep the original runtime handle and complete result. | outer_adapter_forwards_exact_termination_evidence_absence_and_errors_without_mutation
    async fn runtime_termination(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<crate::RuntimeTermination>> {
        self.hosted.runtime_termination(handle).await
    }
    // formal: no decision — Forward runtime inventory directly through the original Hosted Adapter interface.
    async fn runtime_inventory(&self) -> Result<Vec<RuntimeObservation>> {
        self.hosted.runtime_inventory().await
    }
    // formal: no decision — Forward runtime exists for sandbox directly through the original Hosted Adapter interface.
    async fn runtime_exists_for_sandbox(&self, sandbox_id: &str) -> Result<bool> {
        self.hosted.runtime_exists_for_sandbox(sandbox_id).await
    }
    // formal: no decision — Forward hydrate retained runtime directly through the original Hosted Adapter interface.
    async fn hydrate_retained_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
        boot_id: Option<&str>,
        authority: &dyn crate::RetainedRuntimeAuthority,
    ) -> Result<()> {
        self.hosted
            .hydrate_retained_runtime(request, boot_id, authority)
            .await
    }

    // formal: no decision — Forward inspect runtime directly through the original Hosted Adapter interface.
    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<crate::RuntimeInspection>> {
        self.hosted.inspect_runtime(request).await
    }
    // formal: no decision — Forward inspect runtime after directly through the original Hosted Adapter interface.
    async fn inspect_runtime_after(
        &self,
        request: &RuntimeAdoptionRequest,
        admission: &crate::InspectionAdmission,
    ) -> Result<Option<crate::RuntimeInspection>> {
        self.hosted.inspect_runtime_after(request, admission).await
    }
    // formal: no decision — Forward adopt runtime directly through the original Hosted Adapter interface.
    async fn adopt_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeObservation>> {
        self.hosted.adopt_runtime(request).await
    }
    // formal: no decision — Forward reclaim runtime directly through the original Hosted Adapter interface.
    async fn reclaim_runtime(&self, observation: &RuntimeObservation) -> Result<()> {
        self.hosted.reclaim_runtime(observation).await
    }
    // formal: no decision — Forward bootstrap runtime directly through the original Hosted Adapter interface.
    async fn bootstrap_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &v4::BootstrapRuntimeRequest,
    ) -> Result<v4::BootstrapRuntimeResponse> {
        SandboxAdapter::bootstrap_runtime(&self.hosted, handle, request).await
    }
    // formal: no decision — Forward bootstrap prepared runtime directly through the original Hosted Adapter interface.
    async fn bootstrap_prepared_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &v4::BootstrapPreparedRuntimeRequest,
    ) -> Result<v4::BootstrapPreparedRuntimeResponse> {
        self.hosted
            .bootstrap_prepared_runtime(handle, request)
            .await
    }
    // formal: no decision — Forward initialize workspace directly through the original Hosted Adapter interface.
    async fn initialize_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &v4::InitializeWorkspaceRequest,
    ) -> Result<v4::InitializeWorkspaceResponse> {
        SandboxAdapter::initialize_workspace(&self.hosted, handle, request).await
    }
    // formal: no decision — Forward remove workspace directly through the original Hosted Adapter interface.
    async fn remove_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RemoveWorkspaceRequest,
    ) -> Result<v4::RemoveWorkspaceResponse> {
        SandboxAdapter::remove_workspace(&self.hosted, handle, request).await
    }
    // formal: no decision — Forward read open agent notice directly through the original Hosted Adapter interface.
    async fn read_open_agent_notice(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::v4::ReadOpenAgentNoticeRequest,
    ) -> crate::Result<crate::wire::v4::ReadOpenAgentNoticeResponse> {
        self.hosted.read_open_agent_notice(handle, request).await
    }

    // formal: no decision — Forward open agent complete directly through the original Hosted Adapter interface.
    async fn open_agent_complete(
        &self,
        handle: &RuntimeHandle,
        request: &v4::OpenAgentCompleteRequest,
    ) -> Result<v4::OpenAgentCompleteResponse> {
        SandboxAdapter::open_agent_complete(&self.hosted, handle, request).await
    }
    // formal: no decision — Forward purge agent slot directly through the original Hosted Adapter interface.
    async fn purge_agent_slot(
        &self,
        handle: &RuntimeHandle,
        request: &v4::PurgeAgentSlotRequest,
    ) -> Result<v4::PurgeAgentSlotResponse> {
        SandboxAdapter::purge_agent_slot(&self.hosted, handle, request).await
    }
    // formal: no decision — Forward restore and reopen batch directly through the original Hosted Adapter interface.
    async fn restore_and_reopen_batch(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RestoreAndReopenBatchRequest,
    ) -> Result<v4::RestoreAndReopenBatchResponse> {
        SandboxAdapter::restore_and_reopen_batch(&self.hosted, handle, request).await
    }
    // formal: blocked — Carry the actual hosted response through the retained prepared adoption check. | Hosted Adapter trait and Wire receipt | Verify the original returned resources before relaying the response. | v4_hosted_prepared_adoption_keeps_the_seeded_conversation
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

    // formal: core — Compare the exact mutation envelope, slot and conversation of the returned restart. | hosted::backend_policy::restart_receipt
    async fn restart_agent(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RestartAgentRequest,
    ) -> Result<v4::RestartAgentResponse> {
        let response = SandboxAdapter::restart_agent(&self.hosted, handle, request).await?;
        let original = &request.request.agent;
        if !restart_receipt(
            MutationStamp { fence: request.authority_fence, operation: &request.request.rt_op_id, slot: original.agent_id.as_str() },
            MutationStamp { fence: response.authority_fence, operation: &response.receipt.rt_op_id, slot: response.receipt.reopened.agent_id.as_str() },
            original.conversation_id.0.as_ref(),
            response.receipt.reopened.conversation_id.0.as_ref(),
        ) {
            return Err(crate::AdapterError::Rejected(
                "runtime returned mismatched Agent restart evidence".into(),
            ));
        }
        Ok(response)
    }

    // formal: core — Compare the exact mutation envelope and slot before accepting process zero. | hosted::backend_policy::stop_receipt
    async fn stop_agent(
        &self,
        handle: &RuntimeHandle,
        request: &v4::StopAgentRequest,
    ) -> Result<v4::StopAgentResponse> {
        let response = SandboxAdapter::stop_agent(&self.hosted, handle, request).await?;
        if !stop_receipt(
            MutationStamp { fence: request.authority_fence, operation: &request.request.rt_op_id, slot: request.request.slot.as_str() },
            MutationStamp { fence: response.authority_fence, operation: &response.receipt.rt_op_id, slot: response.receipt.slot.as_str() },
            response.receipt.live_processes,
        ) {
            return Err(crate::AdapterError::Rejected(
                "runtime did not prove process-zero for the requested Agent".into(),
            ));
        }
        Ok(response)
    }
    // formal: no decision — Forward rotate credential directly through the original Hosted Adapter interface.
    async fn rotate_credential(
        &self,
        handle: &RuntimeHandle,
        request: &v4::RotateCredentialRequest,
    ) -> Result<v4::RotateCredentialResponse> {
        SandboxAdapter::rotate_credential(&self.hosted, handle, request).await
    }

    // formal: no decision — Forward cache skill archive directly through the original Hosted Adapter interface.
    async fn cache_skill_archive(
        &self,
        handle: &RuntimeHandle,
        archive: &crate::SkillArchive,
    ) -> Result<()> {
        self.hosted.cache_skill_archive(handle, archive).await
    }

    // formal: no decision — Forward install skill directly through the original Hosted Adapter interface.
    async fn install_skill(
        &self,
        handle: &RuntimeHandle,
        request: &v4::InstallSkillRequest,
    ) -> Result<v4::InstallSkillResponse> {
        SandboxAdapter::install_skill(&self.hosted, handle, request).await
    }

    // formal: no decision — Forward reconnect agent directly through the original Hosted Adapter interface.
    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_settings: cma_sandbox_contract::RetainedAgentSettings,
        conversation_id: &str,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        self.hosted
            .reconnect_agent(
                handle,
                authority_fence,
                request,
                retained_settings,
                conversation_id,
                updates,
            )
            .await
    }

    // formal: no decision — Forward reconnect agent for capacity recovery directly through the original Hosted Adapter interface.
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

    // formal: no decision — Forward reconnect agent with prompt directly through the original Hosted Adapter interface.
    async fn reconnect_agent_with_prompt(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_settings: cma_sandbox_contract::RetainedAgentSettings,
        conversation_id: &str,
        recovered_prompt: Option<crate::PromptIdentity>,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        self.hosted
            .reconnect_agent_with_prompt(
                handle,
                authority_fence,
                request,
                retained_settings,
                conversation_id,
                recovered_prompt,
                updates,
            )
            .await
    }

    // formal: no decision — Forward reconnect agent with context directly through the original Hosted Adapter interface.
    async fn reconnect_agent_with_context(
        &self,
        handle: &RuntimeHandle,
        authority_fence: u64,
        request: &AgentOpenRequest,
        retained_settings: cma_sandbox_contract::RetainedAgentSettings,
        conversation_id: &str,
        operation_sequence: u64,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        self.hosted
            .reconnect_agent_with_context(
                handle,
                authority_fence,
                request,
                retained_settings,
                conversation_id,
                operation_sequence,
                updates,
            )
            .await
    }

    // formal: no decision — Forward export agent history directly through the original Hosted Adapter interface.
    async fn export_agent_history(
        &self,
        handle: &RuntimeHandle,
        agent: &AgentSlot,
    ) -> Result<Vec<u8>> {
        self.hosted.export_agent_history(handle, agent).await
    }
    // formal: blocked — Render exact disposable Agent Home exclusions for the original slots. | Path and output vector | Delegate the same request to codex_home::checkpoint_exclusions. | checkpoint_exclusions_are_exact_sorted_disposable_alias_roots
    fn checkpoint_exclusions(&self, agents: &[AgentSlot]) -> Result<Vec<String>> {
        home::checkpoint_exclusions(agents)
    }
    // formal: no decision — Forward resources directly through the original Hosted Adapter interface.
    async fn resources(&self, handle: &RuntimeHandle) -> Result<ResourceReading> {
        self.hosted.resources(handle).await
    }
    // formal: no decision — Forward teardown directly through the original Hosted Adapter interface.
    async fn teardown(&self, handle: &RuntimeHandle) -> Result<()> {
        self.hosted.teardown(handle).await
    }
}
    };
}
