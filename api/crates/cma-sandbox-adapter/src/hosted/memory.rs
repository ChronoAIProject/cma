
#[doc(hidden)]
#[macro_export]
macro_rules! hosted_memory_binding {
    () => {
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use tokio::sync::{mpsc, Mutex};

use super::deployment::provider_request_identity;
use super::{HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt};
use crate::provider::ProviderSandboxRequest;
use crate::wire::v4 as lifecycle;
use crate::wire::{RequestFrame, ResponseFrame, WireFailure, WireOperation};
use crate::{
    AdapterError, AgentHomePlan, AgentSlot, ConversationChannel, ConversationId,
    ConversationUpdate, RuntimeHandle, RuntimeObservation,
};

#[path = "memory_state_binding.rs"]
mod state;
use authority::{MutationLedger, MutationScope};
use credential_requests::CredentialRequests;
use observations::MemoryObservations;
pub use state::InMemoryRuntimeSnapshot;
use state::{
    memory_observation, InstallSkillRequests, LostLifecycleResponses, OpenCompleteReplyPauses,
};
#[path = "memory_authority_binding.rs"]
mod authority;
#[path = "memory_bootstrap_binding.rs"]
mod bootstrap;
#[path = "memory_credential_requests_binding.rs"]
mod credential_requests;
#[path = "memory_home_binding.rs"]
mod home;
#[path = "memory_mutations_binding.rs"]
mod mutations;
#[path = "memory_observations_binding.rs"]
mod observations;
#[path = "memory_prepared_bootstrap_binding.rs"]
mod prepared_bootstrap;
#[path = "memory_probes_binding.rs"]
mod probes;
#[path = "memory_process_binding.rs"]
mod process;
#[path = "memory_workspace_binding.rs"]
mod workspace;

#[cfg(test)]
#[path = "checkpoint_transport_tests.rs"]
pub(super) mod lifecycle_tests;

#[derive(Debug, Clone)]
struct MemoryAgent {
    conversation_id: ConversationId,
    rt_op_id: String,
    boot_id: String,
    accepted_fence: u64,
    prepared_probe_fence: u64,
    launch: lifecycle::AgentProcessPlan,
    output_stream_id: uuid::Uuid,
    running: bool,
    connection_fence: u64,
    observed_attachment: Option<Arc<()>>,
    updates: mpsc::Sender<ConversationUpdate>,
}

#[derive(Debug, Clone)]
struct SlotBinding {
    workspace_id: String,
    worktree: lifecycle::WorktreeTarget,
}

#[derive(Debug, Clone)]
struct MemoryRuntime {
    request: ProviderSandboxRequest,
    boot_id: String,
    installation_ready: bool,
    prepared_install: Option<lifecycle::BootstrapPreparedRuntimeReceipt>,
    bootstrap_operation: Option<String>,
    credential_delivered: bool,
    credential: Option<lifecycle::CredentialPlan>,
    workspaces: BTreeMap<String, lifecycle::PublishedWorkspace>,
    ledger: MutationLedger,
    worktrees: BTreeMap<(String, String), lifecycle::PreparedAgentResources>,
    worktree_bindings: BTreeMap<AgentSlot, SlotBinding>,
    homes: BTreeMap<AgentSlot, AgentHomePlan>,
    agents: BTreeMap<AgentSlot, MemoryAgent>,
    restored_conversations: BTreeMap<AgentSlot, ConversationId>,
    removed_workspaces: BTreeSet<String>,
    purged_slots: BTreeMap<AgentSlot, String>,
}

type WorkspaceRecoveryRequests = StdMutex<Vec<(RuntimeHandle, HostedMutation)>>;
type AppliedReopens = StdMutex<Vec<(String, lifecycle::RuntimeIdentity)>>;
type SandboxMutations = StdMutex<
    Vec<(
        &'static str,
        Option<crate::owner_protocol::SandboxTransportOwner>,
    )>,
>;

/// Deterministic hosted backend with no filesystem or network effects.
#[derive(Clone, Default)]
pub struct InMemoryHostedBackend {
    next_handle: Arc<AtomicU64>,
    runtimes: Arc<Mutex<BTreeMap<RuntimeHandle, MemoryRuntime>>>,
    retained_homes: Arc<Mutex<BTreeMap<String, MemoryRuntime>>>,
    requests: Arc<Mutex<Vec<(RuntimeHandle, RequestFrame)>>>,
    credential_requests: Arc<OnceLock<CredentialRequests>>,
    install_skill_requests: Arc<OnceLock<InstallSkillRequests>>,
    workspace_recovery_requests: Arc<OnceLock<WorkspaceRecoveryRequests>>,
    applied_reopens: Arc<OnceLock<AppliedReopens>>,
    sandbox_mutations: Arc<SandboxMutations>,
    observations: Arc<OnceLock<MemoryObservations>>,
    failures: Arc<StdMutex<VecDeque<WireFailure>>>,
    lost_responses: Arc<StdMutex<VecDeque<WireOperation>>>,
    lost_lifecycle_responses: Arc<OnceLock<LostLifecycleResponses>>,
    open_complete_reply_pauses: Arc<OnceLock<OpenCompleteReplyPauses>>,
    corrupt_install_receipt: Arc<AtomicBool>,
    corrupt_capture_digest: Arc<AtomicBool>,
    inventory_unavailable: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl HostedBackend for InMemoryHostedBackend {
    // formal: no decision — Forward the original handle to the exact in-memory observation.
    async fn observe_runtime(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<Option<RuntimeObservation>> {
        self.observe_memory_runtime(handle).await
    }

    // formal: no decision — Forward the original handle and mutation to the in-memory authority dispatcher.
    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> crate::Result<HostedMutationReceipt> {
        self.dispatch_mutation(handle, request).await
    }

    // formal: no decision — Return the original fixed unbounded headroom without observing an eviction cache.
    fn startup_binding_headroom(&self, _handles: &[RuntimeHandle]) -> Option<usize> {
        // This backend retains all runtime entries; adoption has no eviction cache.
        Some(usize::MAX)
    }
    // formal: no decision — Forward the original provision request to the memory runtime.
    async fn provision(&self, request: ProviderSandboxRequest) -> crate::Result<RuntimeHandle> {
        self.provision_runtime(request).await
    }

    async fn inventory(&self) -> crate::Result<Vec<RuntimeObservation>> {
        if self.inventory_unavailable.load(Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "provider inventory is unavailable".into(),
            ));
        }
        self.runtimes
            .lock()
            .await
            .iter()
            .map(|(handle, runtime)| memory_observation(handle, &runtime.request))
            .collect()
    }

    // formal: core — Compare every field of the requested and retained provider identities before reporting the existing runtime. | hosted::provider_identity_policy::provider_identities_match
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> crate::Result<Option<RuntimeObservation>> {
        let expected = provider_request_identity(request)?;
        let runtimes = self.runtimes.lock().await;
        let Some(runtime) = runtimes.get(handle) else {
            return Ok(None);
        };
        let retained = provider_request_identity(&runtime.request)?;
        use cma_sandbox_adapter::hosted_provider_identity_policy::{provider_identities_match, ProviderIdentityRef};
        let observed = ProviderIdentityRef {
            sandbox_id: &retained.sandbox_id,
            generation: retained.generation,
            image_sha256: &retained.image_sha256,
            spec_fingerprint: &retained.spec_fingerprint,
            runtime_contract: &retained.runtime_contract,
        };
        let requested = ProviderIdentityRef {
            sandbox_id: &expected.sandbox_id,
            generation: expected.generation,
            image_sha256: &expected.image_sha256,
            spec_fingerprint: &expected.spec_fingerprint,
            runtime_contract: &expected.runtime_contract,
        };
        if !provider_identities_match(&observed, &requested) {
            return Err(AdapterError::Rejected(
                "provider runtime belongs to another exact identity".into(),
            ));
        }
        memory_observation(handle, &runtime.request).map(Some)
    }

    async fn reclaim(&self, observation: &RuntimeObservation) -> crate::Result<()> {
        let mut runtimes = self.runtimes.lock().await;
        let removed = state::reclaim(&mut runtimes, observation)?;
        if let Some(runtime) = removed {
            let mut retained = self.retained_homes.lock().await;
            home::retain(runtime, &mut retained)?;
        }
        Ok(())
    }

    // formal: no decision — Forward the original control frame and handle to the in-memory transport.
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> crate::Result<ResponseFrame> {
        self.exchange_control(handle, request).await
    }

    async fn bootstrap_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::BootstrapRuntimeRequest,
    ) -> crate::Result<lifecycle::BootstrapRuntimeResponse> {
        let mut response = self
            .mutate(
                handle,
                MutationScope::Runtime,
                "bootstrap",
                request,
                |runtime, payload| {
                    bootstrap::bootstrap(runtime, payload, || {
                        if let Some(reason) = self
                            .take_workspace_source_refusal(&payload.default_workspace.workspace_id)
                        {
                            return Err(
                                crate::ingress_budget::diagnostic::make_preserving_category(
                                    AdapterError::Rejected,
                                    format_args!("{reason}"),
                                ),
                            );
                        }
                        Ok(())
                    })
                },
            )
            .await?;
        if self.corrupt_install_receipt.swap(false, Ordering::Relaxed) {
            let commands = &mut response.receipt.install_commands;
            if let Some(first) = commands.first_mut() {
                first.index = u32::MAX;
            } else {
                commands.push(crate::CommandReceipt {
                    index: 0,
                    exit_code: 0,
                    stdout_sha256: state::digest(&[]),
                    stderr_sha256: state::digest(&[]),
                });
            }
        }
        Ok(response)
    }

    async fn initialize_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::InitializeWorkspaceRequest,
    ) -> crate::Result<lifecycle::InitializeWorkspaceResponse> {
        if let Some(requests) = self.workspace_recovery_requests.get() {
            requests.lock().unwrap().push((
                handle.clone(),
                HostedMutation::InitializeWorkspace(request.clone()),
            ));
        }
        self.observe_initialize_workspace(handle, request).await
    }

    // formal: no decision — Use the actual Workspace identity to forward the original mutation through the ledger and removal authority.
    async fn remove_workspace(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::RemoveWorkspaceRequest,
    ) -> crate::Result<lifecycle::RemoveWorkspaceResponse> {
        self.mutate(
            handle,
            MutationScope::Workspace(request.request.workspace_id.clone()),
            "remove_workspace",
            request,
            workspace::remove,
        )
        .await
    }

    // formal: no decision — Forward the original numbered request to the in-memory effect and observation.
    async fn open_agent_complete(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::OpenAgentCompleteRequest,
    ) -> crate::Result<lifecycle::OpenAgentCompleteResponse> {
        self.observe_open_complete(handle, request).await
    }

    // formal: no decision — Forward the original guarded Agent slot and Workspace provenance to the ledger and purge rules.
    async fn purge_agent_slot(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::PurgeAgentSlotRequest,
    ) -> crate::Result<lifecycle::PurgeAgentSlotResponse> {
        self.mutate(
            handle,
            MutationScope::agent(request, &request.request.slot)?,
            "purge_agent_slot",
            request,
            |runtime, payload| {
                process::purge_request(runtime, payload, authority::workspace_scope(request)?)
            },
        )
        .await
    }

    async fn restore_and_reopen_batch(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::RestoreAndReopenBatchRequest,
    ) -> crate::Result<lifecycle::RestoreAndReopenBatchResponse> {
        if let Some(requests) = self.workspace_recovery_requests.get() {
            requests.lock().unwrap().push((
                handle.clone(),
                HostedMutation::RestoreAndReopen(request.clone()),
            ));
        }
        self.mutate(
            handle,
            MutationScope::Runtime,
            "restore_and_reopen_batch",
            request,
            |runtime, payload| {
                bootstrap::restore_and_reopen(runtime, payload, request.authority_fence)
            },
        )
        .await
    }

    // formal: no decision — Forward the original Agent slot and fence through the mutation ledger and preparation authority.
    async fn prepare_agent_resources(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::PrepareAgentResourcesRequest,
    ) -> crate::Result<lifecycle::PrepareAgentResourcesResponse> {
        self.mutate(
            handle,
            MutationScope::agent(request, &request.request.resources.agent_id)?,
            "prepare_agent_resources",
            request,
            |runtime, payload| process::adopt_prepared(runtime, payload, request.authority_fence),
        )
        .await
    }

    // formal: no decision — Forward the exact numbered Agent restart through the ledger and retain the original receipt fields.
    async fn restart_agent(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::RestartAgentRequest,
    ) -> crate::Result<lifecycle::RestartAgentResponse> {
        let fence = request.authority_fence;
        self.mutate(
            handle,
            MutationScope::agent(request, &request.request.agent.agent_id)?,
            "restart_agent",
            request,
            |runtime, request| {
                Ok(lifecycle::RestartAgentReceipt {
                    rt_op_id: request.rt_op_id.clone(),
                    reopened: process::reopen(runtime, &request.rt_op_id, &request.agent, fence)?,
                })
            },
        )
        .await
    }

    // formal: no decision — Forward the original slot through the ledger and stop effect, and report the fixed zero-process receipt.
    async fn stop_agent(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::StopAgentRequest,
    ) -> crate::Result<lifecycle::StopAgentResponse> {
        self.mutate(
            handle,
            MutationScope::agent(request, &request.request.slot)?,
            "stop_agent",
            request,
            |runtime, request| {
                process::stop(runtime, &request.slot)?;
                Ok(lifecycle::StopAgentReceipt {
                    rt_op_id: request.rt_op_id.clone(),
                    slot: request.slot.clone(),
                    live_processes: 0,
                })
            },
        )
        .await
    }

    async fn rotate_credential(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::RotateCredentialRequest,
    ) -> crate::Result<lifecycle::RotateCredentialResponse> {
        self.mutate(
            handle,
            MutationScope::Credential,
            "rotate_credential",
            request,
            |runtime, request| {
                if !runtime.installation_ready {
                    return Err(AdapterError::Rejected(
                        "runtime installation is incomplete".into(),
                    ));
                }
                bootstrap::validate_replacement(runtime, &request.credential)?;
                bootstrap::publish_credential(runtime, &request.credential);
                Ok(lifecycle::RotateCredentialReceipt {
                    rt_op_id: request.rt_op_id.clone(),
                    installed: true,
                })
            },
        )
        .await
    }

    async fn install_skill(
        &self,
        handle: &RuntimeHandle,
        request: &lifecycle::InstallSkillRequest,
    ) -> crate::Result<lifecycle::InstallSkillResponse> {
        if let Some(observation) = self.install_skill_requests.get() {
            observation.record(handle, request);
        }
        self.mutate(
            handle,
            MutationScope::agent(request, &request.request.install.agent_id)?,
            "install_skill",
            request,
            mutations::install_skill,
        )
        .await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        authority_fence: u64,
        conversation_id: &str,
        worktree_path: &str,
        _settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> crate::Result<ConversationChannel> {
        use cma_sandbox_adapter::memory_authority_policy::{memory_attachment_live, memory_attachment_scope_matches, memory_attachment_stale_fence, memory_attachment_worktree, MemoryAttachmentScope};
        state::check_authority(Some(slot)).await?;
        let mut runtimes = self.runtimes.lock().await;
        let runtime = runtimes
            .get_mut(handle)
            .ok_or_else(|| AdapterError::Unavailable("runtime is absent".into()))?;
        if !runtime
            .worktrees
            .values()
            .any(|worktree| memory_attachment_worktree(slot.as_str(), worktree.agent_id.as_str(), worktree_path, &worktree.worktree_path))
        {
            return Err(AdapterError::Rejected(
                "attachment worktree differs from the recorded agent worktree".into(),
            ));
        }
        let agent = runtime
            .agents
            .get_mut(slot)
            .filter(|agent| {
                memory_attachment_live(agent.running, &agent.boot_id, &runtime.boot_id, agent.conversation_id.0.as_ref(), conversation_id)
            })
            .ok_or_else(|| AdapterError::Rejected("agent conversation is not live".into()))?;
        if let Some(identity) = super::hosted_control_transport::current_attachment_identity() {
            if !memory_attachment_scope_matches(
                MemoryAttachmentScope {
                    runtime: identity.runtime.as_str(), slot: identity.slot.as_str(), fence: identity.authority_fence,
                    boot: &identity.boot_id, operation: &identity.rt_op_id, conversation: identity.conversation_id.0.as_ref(),
                    stream: identity.stream_id.map(|stream| stream.as_u128()),
                },
                MemoryAttachmentScope {
                    runtime: handle.as_str(), slot: slot.as_str(), fence: agent.accepted_fence,
                    boot: &agent.boot_id, operation: &agent.rt_op_id, conversation: agent.conversation_id.0.as_ref(),
                    stream: agent.output_stream_id.as_u128(),
                },
            ) {
                return Err(AdapterError::Rejected(
                    "attachment differs from the accepted runtime receipt".into(),
                ));
            }
        }
        if let Some(current_fence) = memory_attachment_stale_fence(authority_fence, agent.accepted_fence, agent.connection_fence) {
            return Err(AdapterError::StaleFence { current_fence });
        }
        state::require_current_authority()?;
        agent.connection_fence = authority_fence;
        agent.updates = updates;
        Ok(self.observed_channel(handle, slot, agent))
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> crate::Result<()> {
        let mut runtimes = self.runtimes.lock().await;
        let runtime = runtimes
            .remove(handle)
            .ok_or_else(|| AdapterError::Unavailable(format!("unknown runtime {}", handle.0)))?;
        let mut retained = self.retained_homes.lock().await;
        home::retain(runtime, &mut retained)?;
        Ok(())
    }
}
    };
}
