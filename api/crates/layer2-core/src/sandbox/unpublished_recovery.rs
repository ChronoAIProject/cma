//! Admission for replacing a failed runtime that never published its conversations.
//!
//! CMA generation fences prove that it admitted no turn into this incarnation.
//! They do not prove native idleness: a provider may resume persisted work on
//! reopening. Admission preserves its inspected source and durable quiescence
//! plan; the worker must finish that plan before replacing the old runtime.

use std::collections::BTreeSet;

#[cfg(test)]
use super::lifecycle::{MajorOpKind, OpExecPhase};
use super::store::SandboxStoreError;
#[cfg(test)]
use super::{RuntimeBinding, SandboxStatus};
use super::{
    Agent, AgentStatus, FirstMessageDelivery, QueuedMessageState, Sandbox, SandboxEventKind, Workspace,
};
use crate::seconds_from_rfc3339;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxUnpublishedRecoverySnapshot {
    pub sandbox: Sandbox,
    /// Complete set, including stopped/deleted Agents; never only the live page.
    pub agents: Vec<Agent>,
    pub workspaces: Vec<Workspace>,
}

use cma_sandbox_domain::unpublished_recovery_records::UnpublishedRecoveryAdmission;
pub use cma_sandbox_domain::unpublished_recovery_records::{
    SandboxRecoveryConversationProof, SandboxUnpublishedRecoveryProof,
};

/// Only a trusted composition adapter issues this proof. HTTP input must never
/// supply it. Verify the original native graph/home and same boot around all
/// history reads and exact conversation identity. The provider plan must permit
/// replayable graceful completion without discarding history or user files.
/// A missing/corrupt history or unprovable process identity is a refusal.
#[async_trait::async_trait]
pub trait SandboxUnpublishedRecoveryVerifier: Send + Sync {
    async fn verify(
        &self,
        snapshot: &SandboxUnpublishedRecoverySnapshot,
    ) -> Result<SandboxUnpublishedRecoveryProof, SandboxStoreError>;
}

#[derive(Debug, Clone)]
pub struct SandboxUnpublishedRecoveryRequest {
    pub snapshot: SandboxUnpublishedRecoverySnapshot,
    pub proof: SandboxUnpublishedRecoveryProof,
    pub target_runtime_version: String,
    pub released_runtime: Option<layer3_adapter::ReleasedRuntime>,
    pub automatic: bool,
    pub requested_at: String,
}

#[derive(Debug, Clone)]
pub struct SandboxUnpublishedRecoveryMutation {
    pub sandbox: Sandbox,
    pub event: SandboxEventKind,
}


impl SandboxUnpublishedRecoverySnapshot {
    pub fn home_identity(&self) -> Result<String, SandboxStoreError> {
        self.sandbox
            .lifecycle
            .home
            .as_ref()
            .filter(|home| !home.released)
            .and_then(|home| home.attachment())
            .ok_or_else(refused)?
            .identity()
            .map_err(|_| refused())
    }

    pub fn runtime_generation(&self) -> Result<u64, SandboxStoreError> {
        self.sandbox
            .unpublished_recovery_binding()
            .and_then(|binding| binding.provision_generation)
            .filter(|generation| *generation > 0)
            .ok_or_else(refused)
    }

    /// Validate before any provider read, and again in the admission transaction.
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        self.sandbox.validate().map_err(|_| refused())?;
        if !self.sandbox.unpublished_recovery_candidate()
            || (self.runtime_generation()? != self.sandbox.lifecycle.runtime_generation_high_water
                && !self.sandbox.unpublished_allocation_source())
            || (self.sandbox.unpublished_allocation_source() && !self.agents.is_empty())
        {
            return Err(refused());
        }
        self.home_identity()?;
        let generation = self.runtime_generation()?;
        let mut ids = BTreeSet::new();
        for agent in &self.agents {
            agent.validate_conversation().map_err(|_| refused())?;
            // Deletion may retain an interrupted turn or delivery record as
            // history. Only completed deletion with no remaining obligations
            // makes that history incapable of dispatch; the work, operation and
            // runtime-publication fences below still apply to every Agent.
            let deleted = agent.status == AgentStatus::Deleted;
            if !ids.insert(&agent.id)
                || agent.sandbox_id != self.sandbox.id
                || agent.owner != self.sandbox.owner
                || agent.operation_lease().is_some()
                || agent.work.pending_skill().is_some()
                || agent.work.lease.is_some()
                || (deleted
                    && (agent
                        .deleted_at
                        .as_deref()
                        .and_then(seconds_from_rfc3339)
                        .is_none()
                        || !agent.work.cleanup_debt.is_empty()
                        || agent.requested_stop_reason.is_some()
                        || !agent.conversation.queued_messages.is_empty()))
                || agent
                    .conversation
                    .runtime_generation
                    .is_some_and(|old| old >= generation)
                || agent
                    .conversation
                    .operation
                    .as_ref()
                    .is_some_and(|operation| {
                        operation.runtime_generation >= generation || operation.blocks_dispatch()
                    })
                || agent
                    .conversation
                    .first_message
                    .as_ref()
                    .is_some_and(|first| {
                        // dispatch_generation is an Agent work-authority fence,
                        // not a Sandbox runtime generation.
                        !deleted
                            && !first.is_terminal()
                            && first.state != FirstMessageDelivery::Queued
                    })
                || agent
                    .conversation
                    .queued_messages
                    .iter()
                    .any(|message| message.state != QueuedMessageState::Queued)
            {
                return Err(refused());
            }
            // Runtime loss clears process receipts, including OpenConversation.
            // The original conversation identity, complete publication-log scan
            // in the store, and native proof authorize reopening it instead.
            if agent.status.is_live()
                && (agent.status != AgentStatus::Paused
                    || agent.conversation.active_turn.is_some()
                    || agent.requested_stop_reason.is_some()
                    || agent.conversation.runtime_generation.is_none()
                    || agent
                        .conversation
                        .conversation_id
                        .as_ref()
                        .is_none_or(|id| id.trim().is_empty()))
            {
                return Err(refused());
            }
        }
        let mut workspace_ids = BTreeSet::new();
        for workspace in &self.workspaces {
            workspace
                .validate_for_admission(&self.sandbox, self.sandbox.status)
                .map_err(|_| refused())?;
            if !workspace_ids.insert(&workspace.id)
                || workspace.sandbox_id != self.sandbox.id
                || workspace.owner != self.sandbox.owner
                || !(workspace.work_is_settled()
                    || (self.agents.is_empty() && workspace.is_unclaimed_initial_prepare()))
            {
                return Err(refused());
            }
        }
        // An early provisioning failure is only recoverable without any Agent.
        if !self.agents.is_empty()
            && self
                .sandbox
                .failure
                .as_ref()
                .is_some_and(|failure| failure.class == "provisioning_failed")
        {
            return Err(refused());
        }
        Ok(())
    }
}

impl UnpublishedRecoveryAdmission for SandboxUnpublishedRecoverySnapshot {
    fn validate_unpublished_proof(
        &self,
        proof: &SandboxUnpublishedRecoveryProof,
    ) -> Result<(), SandboxStoreError> {
        let snapshot = self;
        snapshot.validate()?;
        proof.validate_provider_plan().map_err(|_| refused())?;
        super::unpublished_recovery_reservation::validate_reserved_provision(proof, snapshot)?;
        let runtime = snapshot
            .sandbox
            .unpublished_recovery_binding()
            .ok_or_else(refused)?;
        if proof.sandbox_id != snapshot.sandbox.id
            || proof.runtime_id != runtime.runtime_id
            || proof.runtime_generation != snapshot.runtime_generation()?
            || proof.home_identity != snapshot.home_identity()?
            || proof.boot_id.as_ref().is_some_and(|boot| !hex(boot, 32))
            || (!snapshot.agents.is_empty() && proof.boot_id.is_none())
            || (proof.boot_id.is_none() && !proof.runtime_process_absent)
            || (snapshot.sandbox.unpublished_allocation_source() && proof.boot_id.is_some())
            || proof
                .boot_id
                .as_ref()
                .is_some_and(|boot| runtime.boot_id.as_ref().is_some_and(|held| held != boot))
            || (snapshot
                .workspaces
                .iter()
                .any(|workspace| !workspace.work_is_settled())
                && !proof.runtime_process_absent)
        {
            return Err(refused());
        }
        let expected = snapshot
            .agents
            .iter()
            .filter(|agent| agent.status.is_live())
            .map(|agent| {
                (
                    &agent.id,
                    agent
                        .conversation
                        .conversation_id
                        .as_deref()
                        .unwrap_or_default(),
                )
            })
            .collect::<BTreeSet<_>>();
        let actual = proof
            .conversations
            .iter()
            .map(|proof| (&proof.agent_id, proof.conversation_id.as_str()))
            .collect::<BTreeSet<_>>();
        if actual != expected
            || actual.len() != proof.conversations.len()
            || proof
                .conversations
                .iter()
                .any(|proof| !hex(&proof.history_sha256, 64))
        {
            return Err(refused());
        }
        Ok(())
    }
}

mod admission;
pub use admission::apply_unpublished_runtime_recovery;

fn hex(value: &str, size: usize) -> bool {
    value.len() == size
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn refused() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("unpublished runtime recovery proof is not complete")
}

#[cfg(test)]
#[path = "unpublished_recovery_tests.rs"]
mod tests;
