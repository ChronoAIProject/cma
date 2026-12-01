use super::{
    support::{adapter_failure, bump_log_sequence, claimed_fence, WorkerFailure},
    AgentWorker,
};
use crate::sandbox::live_agent_stopper::DurableAgentControlReceipt;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentWorkMutation, AgentWorkPublication, AgentWorkPublicationParents, SandboxStoreError,
    VersionedWorktree,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, AgentStatus, AgentStopReason, AgentWorkStep, SandboxEventKind,
    WorktreeStatus,
};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentPayload};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::AgentSlot;
use std::time::SystemTime;

impl AgentWorker {
    pub(in crate::sandbox::agent_worker) async fn dispatch_owner_stop(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<(DurableAgentControlReceipt, AgentWorkPublicationParents), WorkerFailure> {
        let invalid = || {
            WorkerFailure::retryable(
                "agent_stop_lineage_changed",
                "owner Stop has no current retained runtime",
            )
        };
        if lease.op_kind != MajorOpKind::StopAgent
            || lease.phase != OpExecPhase::Executing
            || agent.requested_stop_reason != Some(AgentStopReason::Owner)
        {
            return Err(invalid());
        }
        let context = self.owner_stop_context(agent).await?.ok_or_else(invalid)?;
        let runtime = context.sandbox.runtime.as_ref().ok_or_else(invalid)?;
        let generation = runtime
            .provision_generation
            .filter(|generation| *generation > 0)
            .ok_or_else(invalid)?;
        let boot_id = runtime
            .boot_id
            .clone()
            .filter(|boot| !boot.is_empty())
            .ok_or_else(invalid)?;
        let home_identity = context
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or_else(invalid)?
            .identity()
            .map_err(adapter_failure)?;
        let request = FencedRequest::new_v4(
            lease.op_fence,
            StopAgentPayload {
                rt_op_id: lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("stop_agent")
                    .to_string(),
                slot: AgentSlot::new(agent.id.as_str()),
            },
            MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: context.sandbox.id.to_string(),
                    generation,
                    home_identity,
                    boot_id,
                },
                workspace_id: Some(context.workspace.id.to_string()),
            },
        );
        let response = self
            .dependencies
            .adapter
            .stop_agent(&context.runtime, &request)
            .await
            .map_err(adapter_failure)?;
        let acknowledgement =
            DurableAgentControlReceipt::stop(&request, response).map_err(adapter_failure)?;
        Ok((acknowledgement, context.publication_parents()))
    }

    async fn prove_owner_stop(
        &self,
        agent: &Agent,
    ) -> Result<Option<AgentWorkPublicationParents>, WorkerFailure> {
        if !self.config.owner_stop_settlement_enabled
            || agent.requested_stop_reason != Some(AgentStopReason::Owner)
            || agent.conversation.active_turn.is_none()
        {
            return Ok(None);
        }
        let Some(context) = (match self.owner_stop_context(agent).await {
            Ok(context) => context,
            Err(failure) if failure.is_retryable() => return Err(failure),
            Err(_) => return Ok(None),
        }) else {
            return Ok(None);
        };
        match self.dependencies.store.has_owner_stop_receipt(agent).await {
            Ok(true) => Ok(Some(context.publication_parents())),
            Ok(false) => Ok(None),
            Err(SandboxStoreError::Unavailable(detail)) => {
                Err(WorkerFailure::retryable("agent_store_unavailable", detail))
            }
            Err(SandboxStoreError::Conflict) => Err(WorkerFailure::retryable(
                "agent_store_unavailable",
                "owner Stop acknowledgement changed during settlement",
            )),
            Err(_) => Ok(None),
        }
    }

    pub(super) async fn publish_stopped(
        &self,
        mut agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let Some(reason) = agent.requested_stop_reason.clone() else {
            return self.invalid_cleanup(agent, now).await;
        };
        if !agent.status.is_live() {
            return self.invalid_cleanup(agent, now).await;
        }
        let expected = agent.revision;
        let fence = claimed_fence(&agent, &self.config.holder)?;
        let started = tokio::time::Instant::now();
        let previous = agent.status;
        let mut worktree = self
            .dependencies
            .store
            .get_worktree(&agent.worktree_id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        let parents = if worktree.status == WorktreeStatus::Ready {
            match self.prove_owner_stop(&agent).await {
                Ok(parents) => parents,
                Err(failure) => {
                    return self
                        .handle_failure(agent, failure, now + started.elapsed())
                        .await;
                }
            }
        } else {
            None
        };
        let stamp = if parents.is_some() {
            rfc3339_at(now + started.elapsed())
        } else {
            rfc3339_at(now)
        };
        let settlement = if let Some(parents) = parents {
            let mut settled = agent.clone();
            let logs = settled
                .settle_owner_stop(&stamp)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            (!logs.is_empty()).then_some((parents, settled.conversation, logs))
        } else {
            None
        };
        let versioned = match worktree.status {
            WorktreeStatus::Creating => {
                let expected_revision = worktree.revision;
                worktree
                    .transition(WorktreeStatus::Failed)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                Some(VersionedWorktree {
                    expected_revision,
                    worktree,
                })
            }
            WorktreeStatus::Ready | WorktreeStatus::Failed => None,
            WorktreeStatus::Removing | WorktreeStatus::Removed => {
                return self.invalid_cleanup(agent, now).await;
            }
        };
        agent
            .work
            .advance(
                &self.config.holder,
                fence,
                AgentWorkStep::None,
                stamp.clone(),
            )
            .map_err(|_| SandboxStoreError::Conflict)?;
        agent
            .transition(AgentStatus::Stopped, stamp.clone(), Some(reason.clone()))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        bump_log_sequence(&mut agent, 1)?;
        self.dependencies
            .registry
            .fence(&agent.id, agent.conversation.runtime_generation, fence);
        let id = agent.id.clone();
        let mutation = AgentWorkMutation {
            expected_agent_revision: expected,
            holder: self.config.holder.clone(),
            fence,
            agent,
            worktree: versioned,
            appended_at: stamp,
            sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
                agent_id: id,
                from: previous,
                to: AgentStatus::Stopped,
            }),
            agent_logs: vec![AgentLogKind::Stopped {
                reason: reason.as_str().into(),
            }],
        };
        let store = &self.dependencies.store;
        if let Some((parents, mut conversation, mut logs)) = settlement {
            let mut settled = mutation.clone();
            conversation.last_seq = settled.agent.conversation.last_seq;
            settled.agent.conversation = conversation;
            bump_log_sequence(&mut settled.agent, logs.len())?;
            logs.append(&mut settled.agent_logs);
            settled.agent_logs = logs;
            match store.try_publish_agent_work(settled, parents).await {
                Ok(AgentWorkPublication::Published) => return Ok(()),
                Ok(AgentWorkPublication::KnownAborted) => return Err(SandboxStoreError::Conflict),
                // The additional terminal event must never consume the final Stop reserve.
                Err(SandboxStoreError::AgentLogCapacityExceeded) => {}
                Err(error) => return Err(error),
            }
        }
        store.commit_agent_work(mutation).await
    }
}
