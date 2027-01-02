use std::sync::{Arc, Weak};
use std::time::SystemTime;

use layer2_core::agent_ownership::{
    execution_authority, AgentPlacementTarget, Authority, WorkScope,
};
use layer2_core::sandbox::store::{AgentStartupReady, SandboxStoreError};
use layer2_core::SandboxId;

use super::attempt::scoped_store_unavailable;
use super::startup_support::UPDATE_BUFFER;
use super::support::effects::{AgentOperationClaim, ScopedAgentConnections};
use super::{AgentWorker, ConnectionSweep};
use crate::sandbox::live_agents::{InputStatus, LiveAgentTarget, RetainedInputAction};
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use crate::store::MongoSandboxStore;

impl super::AgentWorkerConfig {
    pub(crate) fn with_parent_not_ready_pacing(mut self, enabled: bool) -> Self {
        self.parent_not_ready_pacing_enabled = enabled;
        self
    }
}

impl AgentWorker {
    pub(crate) async fn reconcile_connections_in(
        &self,
        now: SystemTime,
        scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError> {
        if scope.buckets.is_empty() {
            return Ok(0);
        }
        self.scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?
            .effects
            .connections
            .reconcile_in(scope, now)
            .await
    }

    pub(crate) async fn reconcile_connection_slice_in(
        &self,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        if scope.buckets.is_empty() {
            *sweep = ConnectionSweep::default();
            return Ok(true);
        }
        self.scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?
            .effects
            .connections
            .reconcile_slice_in(scope, now, sweep)
            .await
    }
}

struct ScopedConnections {
    worker: Weak<AgentWorker>,
    store: Arc<MongoSandboxStore>,
}

impl AgentWorker {
    pub(crate) fn scoped_connections(
        self: &Arc<Self>,
        store: Arc<MongoSandboxStore>,
    ) -> Arc<dyn ScopedAgentConnections> {
        Arc::new(ScopedConnections {
            worker: Arc::downgrade(self),
            store,
        })
    }

    pub(in crate::sandbox) fn prepared_ready_targets(
        receipt: &PreparedCreateReceipt,
        runtime_generation: u64,
    ) -> Vec<LiveAgentTarget> {
        let fallback_conversation = receipt.resources.receipt.conversation_id.0.as_ref();
        receipt
            .lineage
            .reserved
            .workspaces
            .iter()
            .flat_map(|workspace| workspace.agents.iter())
            .filter_map(|member| {
                let conversation_id = member
                    .conversation_id
                    .as_deref()
                    .unwrap_or(fallback_conversation);
                (!conversation_id.is_empty()).then(|| LiveAgentTarget {
                    agent_id: member.id.clone(),
                    conversation_id: conversation_id.to_owned(),
                    runtime_generation,
                })
            })
            .collect()
    }

    pub(in crate::sandbox) async fn attach_prepared_ready(
        &self,
        store: &MongoSandboxStore,
        sandbox_id: &SandboxId,
        targets: &[LiveAgentTarget],
    ) {
        let Some(coordinator) = self.config.ownership.as_ref() else {
            store.notify_prepared_agent_command_ready(sandbox_id);
            return;
        };
        for target in targets {
            let placement = AgentPlacementTarget {
                agent_id: target.agent_id.clone(),
                sandbox_id: sandbox_id.clone(),
            };
            let authority = match coordinator.acquire_target(&placement).await {
                Ok(Some(authority)) => authority,
                Ok(None) => continue,
                Err(error) => {
                    tracing::debug!(
                        agent_id = %target.agent_id,
                        sandbox_id = %sandbox_id,
                        %error,
                        "Prepared Agent immediate ownership acquisition failed"
                    );
                    continue;
                }
            };
            if authority.placement_target() != Some(&placement) || !authority.is_current() {
                continue;
            }
            let attached = authority
                .run(Box::pin(self.attach_prepared_target(
                    store, &authority, target, sandbox_id,
                )))
                .await;
            match attached {
                Ok(Ok(_)) => self.wake_command_scheduler(&target.agent_id),
                Ok(Err(error)) => {
                    tracing::debug!(
                        agent_id = %target.agent_id,
                        sandbox_id = %sandbox_id,
                        %error,
                        "Prepared Agent immediate attach deferred to reconciliation"
                    );
                }
                Err(_) => {
                    tracing::debug!(
                        agent_id = %target.agent_id,
                        sandbox_id = %sandbox_id,
                        "Prepared Agent ownership lost during immediate attach"
                    );
                }
            }
        }
        store.notify_prepared_agent_command_ready(sandbox_id);
    }

    // formal: blocked — Astra, runtime IO. Apply sandbox::live_agents::input_rule::retained_input_action before replacing the prepared receiver and revalidate its settings acknowledgement. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_keeps_active_output_and_reconnects_for_the_waiting_message
    async fn attach_prepared_target(
        &self,
        store: &MongoSandboxStore,
        authority: &Authority,
        target: &LiveAgentTarget,
        sandbox_id: &SandboxId,
    ) -> Result<bool, SandboxStoreError> {
        if authority.token.agent_id != target.agent_id || !authority.is_current() {
            return Err(SandboxStoreError::Conflict);
        }
        let registry = &self.dependencies.registry;
        let _attachment = registry.lock_verified_attachment(&target.agent_id).await;
        let closed_before_read = registry.closed_input_recorder(target, &authority.token);
        let observed = store
            .read_runtime_attachment(&authority.token, None)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        if observed.agent.managed_context_for_replay().is_some()
            || observed.agent.settings_pending()
        {
            // Verified retained recovery settles pending configuration before publishing.
            return Ok(false);
        }
        if observed.sandbox.id != *sandbox_id
            || observed.attachment.conversation_id != target.conversation_id
            || observed.attachment.conversation_generation != target.runtime_generation
            || !authority.is_current()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let fence = observed.attachment.authority_fence;
        let reuse = match registry.retained_input_action(
            target,
            &authority.token,
            fence,
            closed_before_read,
            observed.agent.conversation.active_turn,
            None,
        ) {
            RetainedInputAction::Reuse => true,
            RetainedInputAction::KeepRecording => return Ok(false),
            RetainedInputAction::Replace => false,
        };
        if !reuse {
            if registry
                .published_attachment(target)
                .is_some_and(|recording| recording.identity().authority_fence > fence)
            {
                return Err(SandboxStoreError::Conflict);
            }
            let (updates, receive) = tokio::sync::mpsc::channel(UPDATE_BUFFER);
            let channel = self
                .reconnect_runtime_witness(authority, &observed, updates, None, None)
                .await
                .map_err(SandboxStoreError::from)?;
            if channel.conversation_id.as_deref() != Some(target.conversation_id.as_str()) {
                return Err(SandboxStoreError::Conflict);
            }
            let current = store
                .read_runtime_attachment(&authority.token, None)
                .await?
                .ok_or(SandboxStoreError::Conflict)?;
            if !authority.is_current()
                || current.attachment != observed.attachment
                || current.worktree != observed.worktree
                || !super::same_recovery_observation(&observed.agent, &current.agent)
                || registry
                    .published_attachment(target)
                    .is_some_and(|recording| recording.identity().authority_fence > fence)
            {
                return Err(SandboxStoreError::Conflict);
            }
            let restored = channel.input.restored_choices();
            registry
                .attach_verified_runtime(
                    &current,
                    channel.input,
                    receive,
                    self.dependencies.updates.clone(),
                    false,
                )
                .map_err(|_| SandboxStoreError::Conflict)?;
            store
                .record_advisory_choice_restore(&observed, &current, restored, true)
                .await;
        }
        if !authority.is_current()
            || !matches!(
                registry.verified_input_status(target, &authority.token, fence),
                InputStatus::Usable
            )
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(!reuse)
    }
}

#[async_trait::async_trait]
impl ScopedAgentConnections for ScopedConnections {
    async fn reconcile_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker
            .reconcile_scoped_connections(self.store.as_ref(), scope, now)
            .await
    }

    async fn reconcile_slice_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker
            .reconcile_scoped_connection_slice(self.store.as_ref(), scope, now, sweep)
            .await
    }

    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        let startup = claim
            .startup
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        let authority = execution_authority()
            .filter(|authority| {
                authority.token.agent_id == receipt.agent_id
                    && Some(authority.token.epoch) == startup.receiver_epoch
                    && authority.is_current()
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let target = LiveAgentTarget {
            agent_id: receipt.agent_id.clone(),
            conversation_id: receipt.conversation_id.clone(),
            runtime_generation: receipt.runtime_generation,
        };
        worker
            .attach_runtime_witness(
                self.store.as_ref(),
                &authority,
                &target,
                &startup.sandbox.id,
                Some((startup, receipt)),
            )
            .await?;
        if startup.first_command.is_some() {
            worker.wake_command_scheduler(&receipt.agent_id);
        }
        Ok(())
    }
}
