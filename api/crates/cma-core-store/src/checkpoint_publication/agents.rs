//! What a checkpoint publication proves about the live Agents of its Sandbox.

use layer2_core::sandbox::{
    store::{validate_checkpoint_mutation, SandboxCheckpointMutation, SandboxStoreError},
    Sandbox,
};
use mongodb::{bson::doc, ClientSession};

use super::publish::{CheckpointPublication, CheckpointPublicationPort, PublishError};
use crate::{
    agent_log_segments::{capture::capture_transaction, transaction_scope::TransactionScope},
    lifecycle_transaction::checkpoint_capture::scan_checkpoint_log,
    worktrees::rules::cas_matched_one,
};

/// Every publication advances this field of each live Agent, so a later append conflicts with it.
const FENCE: &str = "checkpoint_publication_fence";

impl<P: CheckpointPublicationPort> CheckpointPublication<'_, P> {
    /// Prove the logs that are kept in segments and fence their live Agents.
    // formal: core — Capture each live log, validate the checkpoint against all of them and fence each live Agent once. | MongoDB driver and Layer 2 checkpoint validation | A checkpoint of an exported snapshot reads no live log. A stopped Agent keeps its stored end. | worktrees::rules::cas_matched_one
    pub(super) async fn prove_scoped_agents(
        &self,
        current: &Sandbox,
        mutation: &SandboxCheckpointMutation,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(), PublishError> {
        if mutation.nonblocking {
            return validate_checkpoint_mutation(current, &[], mutation)
                .map_err(PublishError::Domain);
        }
        let mut agents = Vec::new();
        for agent in self.port.scoped_agents(&current.id, scope).await? {
            let through = if agent.status.is_live() {
                capture_transaction(self.port.logs(), &agent, scope)
                    .await?
                    .through()
            } else {
                agent.conversation.last_seq
            };
            agents.push((agent, through));
        }
        validate_checkpoint_mutation(current, &agents, mutation)?;
        for (agent, _) in agents.iter().filter(|(agent, _)| agent.status.is_live()) {
            let filter = self.port.scoped_agent_fence(agent, scope).await?;
            let fenced = scope
                .update_one(
                    self.port.logs().agents,
                    filter,
                    doc! { "$inc": { FENCE: 1_i64 } },
                )
                .await
                .map_err(PublishError::Driver)?;
            if !cas_matched_one(fenced.matched_count) {
                return Err(SandboxStoreError::Conflict.into());
            }
        }
        Ok(())
    }

    /// Prove the logs without segments and fence their live Agents.
    // formal: blocked — Scan each live log, validate the checkpoint against all of them and fence each live Agent once. | Awaited MongoDB driver | Layer 2 validates the checkpoint and the status rule of the Agent names the live ones; a checkpoint of an exported snapshot reads no live log. | store::sandbox_mongo_integration_tests::background_checkpoint_tests::background_checkpoint_mongo_publishes_without_reading_or_fencing_live_agents
    pub(super) async fn prove_scanned_agents(
        &self,
        current: &Sandbox,
        mutation: &SandboxCheckpointMutation,
        session: &mut ClientSession,
    ) -> Result<(), PublishError> {
        if mutation.nonblocking {
            // The model requires the exact durable capture, lease and verified
            // export receipt. Current live logs belong to the next snapshot.
            return validate_checkpoint_mutation(current, &[], mutation)
                .map_err(PublishError::Domain);
        }
        let stored = self
            .core
            .load_sandbox_agents(&current.id, session, P::observe_read, P::read_agent)
            .await?;
        let mut agents = Vec::with_capacity(stored.len());
        for agent in stored {
            let through = if agent.status.is_live() {
                match self.port.capture_unscoped(&agent, session).await? {
                    Some(source) => source.through(),
                    None => scan_checkpoint_log(self.port.logs(), &agent, session, |_| Ok(()))
                        .await?
                        .entry_count(),
                }
            } else {
                agent.conversation.last_seq
            };
            agents.push((agent, through));
        }
        validate_checkpoint_mutation(current, &agents, mutation)?;
        // Real writes serialize against Agent changes and log appends after our snapshot.
        for (agent, _) in agents.iter().filter(|(agent, _)| agent.status.is_live()) {
            self.port.fence_agent(agent, FENCE, session).await?;
        }
        Ok(())
    }
}
