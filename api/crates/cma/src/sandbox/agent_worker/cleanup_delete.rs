//! Execute Delete Agent's bounded purge against its claimed receiver.

use super::super::{
    support::{constructed, effects::AgentOperationClaim},
    AgentWorker,
};
use crate::sandbox::worker::fenced_timeout::{confirmed_transition, ExecError, Outcome};
use cma_operation_runner::fenced_timeout::delete_agent_rules::entry::{
    delete_worker_entry, DeleteWorkerAgent, DeleteWorkerEntry, DeleteWorkerScope, DeleteWorkerSlot,
};
use cma_operation_runner::fenced_timeout::delete_agent_rules::{
    delete_purge_action, delete_receiver_action, delete_receiver_budget_ms, DeletePurgeAction,
    DeletePurgeReply, DeleteReceiverAction, DeleteReceiverObservation, DeleteReceiverTarget,
    DeleteRuntimeObservation,
};
use cma_operation_runner::receiver::ReceiverQuiescence;
use layer2_core::{sandbox::store::SandboxStoreError, AgentId};
use layer3_adapter::wire::{
    v4::{MutationProvenance, PurgeAgentSlotPayload, RuntimeIdentity},
    FencedRequest,
};

impl AgentWorker {
    // Replica case: sandbox::agent_worker_tests::cleanup_scheduling_tests::cleanup_continuation_preserves_fresh_claims_and_exact_effect_order
    // Replica case: sandbox::agent_worker_tests::cleanup_scheduling_tests::cleanup_continuation_purges_after_numbered_deadline_under_live_custody
    // formal: open — Join the observed Agent and parents to the bounded purge and terminal write.
    pub(super) async fn run_claimed_agent_delete(
        &self,
        store: &crate::store::MongoSandboxStore,
        claim: &AgentOperationClaim,
        id: &AgentId,
    ) -> Result<Outcome, ExecError> {
        let operation = &claim.context;
        let receiver = operation.receiver_claim();
        let lease = receiver.lease;
        let agent = self.dependencies.store.get_agent(id).await?;
        let slot = match receiver.target {
            ReceiverQuiescence::AgentSlot {
                runtime,
                boot,
                slot,
                fence,
            } => Some(DeleteWorkerSlot {
                agent: slot,
                fence,
                runtime,
                boot,
            }),
            _ => None,
        };
        let (agent, slot) = match delete_worker_entry(
            DeleteWorkerScope {
                owner: claim.owner.as_str(),
                sandbox: receiver.sandbox,
                workspace: claim.workspace_id.as_str(),
                worktree: claim.worktree_id.as_str(),
                status: claim.status,
            },
            agent.as_ref().map(|agent| DeleteWorkerAgent {
                agent,
                scope: DeleteWorkerScope {
                    owner: agent.owner.as_str(),
                    sandbox: agent.sandbox_id.as_str(),
                    workspace: agent.workspace_id.as_str(),
                    worktree: agent.worktree_id.as_str(),
                    status: agent.status,
                },
            }),
            id.as_str(),
            lease.op_fence,
            lease.phase,
            slot,
        ) {
            DeleteWorkerEntry::Superseded => return Ok(Outcome::Superseded),
            DeleteWorkerEntry::MismatchedProof => return Err(ExecError::MismatchedProof),
            DeleteWorkerEntry::Inspect { agent, slot } => (agent, slot),
        };
        let context = constructed(|| self.control_context(agent, lease))
            .await
            .map_err(|failure| SandboxStoreError::Unavailable(failure.to_string()))?;
        let target = DeleteReceiverTarget {
            workspace: &claim.worktree.workspace,
            checkout: &claim.worktree.name,
            slot: agent.id.as_str(),
            runtime: slot.runtime,
            boot: slot.boot,
            generation: receiver.generation,
            home: &claim.home_identity,
        };
        let home = context
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|home| home.identity().ok());
        match delete_receiver_action(
            target,
            DeleteReceiverObservation {
                workspace: &context.workspace.name,
                checkout: &context.worktree.name,
                slot: context.worktree.agent_id.as_ref().map(AgentId::as_str),
                runtime: context
                    .sandbox
                    .runtime
                    .as_ref()
                    .map(|binding| DeleteRuntimeObservation {
                        id: binding.runtime_id.as_str(),
                        boot: binding.boot_id.as_deref(),
                        generation: binding.provision_generation,
                    }),
                home: home.as_deref(),
                parent: context.sandbox.status,
            },
        ) {
            DeleteReceiverAction::Superseded => return Ok(Outcome::Superseded),
            DeleteReceiverAction::AwaitingQuiescence => return Ok(Outcome::AwaitingQuiescence),
            DeleteReceiverAction::CheckCustody => {}
        }

        let started = std::time::SystemTime::now();
        let now_ms = started
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(ExecError::InvalidDeadline)?;
        let Some(remaining_ms) = delete_receiver_budget_ms(now_ms, lease.lease_until_ms) else {
            return Ok(Outcome::AwaitingQuiescence);
        };
        self.dependencies
            .registry
            .fence(id, agent.conversation.runtime_generation, lease.op_fence);
        let request = FencedRequest::new_v4(
            lease.op_fence,
            PurgeAgentSlotPayload {
                rt_op_id: lease
                    .effect_keys(id.as_str())
                    .supervisor_operation_key("purge_agent_slot")
                    .to_string(),
                slot: layer3_adapter::AgentSlot::new(id.as_str()),
                worktree: Some(claim.worktree.clone()),
            },
            MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: agent.sandbox_id.to_string(),
                    generation: target.generation,
                    home_identity: target.home.to_owned(),
                    boot_id: target.boot.to_owned(),
                },
                workspace_id: Some(agent.workspace_id.to_string()),
            },
        );
        let attempt = tokio::time::timeout(
            std::time::Duration::from_millis(remaining_ms),
            self.dependencies
                .adapter
                .purge_agent_slot(&context.runtime, &request),
        )
        .await;
        let reply = match attempt {
            Ok(Ok(receipt)) => DeletePurgeReply::Acknowledged(receipt),
            Ok(Err(layer3_adapter::AdapterError::StaleFence { .. })) => {
                DeletePurgeReply::StaleFence
            }
            Ok(Err(layer3_adapter::AdapterError::AccessRevoked)) => DeletePurgeReply::AccessRevoked,
            Ok(Err(error)) => DeletePurgeReply::Failed(error),
            Err(_) => DeletePurgeReply::AttemptExpired,
        };
        let response = match delete_purge_action(reply) {
            DeletePurgeAction::Settle(response) => response,
            DeletePurgeAction::StaleFence => return Ok(Outcome::StaleFence),
            DeletePurgeAction::Superseded => return Ok(Outcome::Superseded),
            DeletePurgeAction::Retry(error) => {
                return constructed(|| self.retry_control_receiver(store, agent, lease, error))
                    .await
                    .map_err(Into::into);
            }
            DeletePurgeAction::AwaitingQuiescence => return Ok(Outcome::AwaitingQuiescence),
        };
        let finished_at = layer2_core::now_rfc3339();
        let terminal = constructed(|| {
            store.finish_active_agent_delete(agent, lease, &request, &response, &finished_at)
        })
        .await?;
        Ok(confirmed_transition(terminal).resolve(Outcome::Published))
    }
}
