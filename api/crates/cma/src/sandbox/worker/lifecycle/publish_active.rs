//! Verify the batch and its participant positions inside the publication transaction.

use std::collections::BTreeMap;

use cma_operation_runner::fenced_timeout::revive_rules::{
    revive_participant_roster_matches, revive_reopened_roster, ReviveParticipant,
};
use layer2_core::sandbox::{Agent, AgentStatus};
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::{AgentReopenOutcome, Reopened, RetainedDirectoryTombstone};
use layer3_adapter::{AdapterError, Result, RuntimeHandle};

use super::conversations::DispatchedRetainedReopen;
use super::reopen_owned::{ReopenAuthority, RetainedAgentPosition};

pub(crate) struct VerifiedRetainedReopen {
    outcomes: Vec<(RetainedAgentPosition, AgentReopenOutcome)>,
    acknowledged_tombstones: Vec<RetainedDirectoryTombstone>,
    runtime: RuntimeHandle,
    boot_id: String,
    authority_fence: u64,
    rt_op_id: String,
}

impl VerifiedRetainedReopen {
    pub(crate) fn outcomes(&self) -> &[(RetainedAgentPosition, AgentReopenOutcome)] {
        &self.outcomes
    }

    pub(crate) fn acknowledged_tombstones(&self) -> &[RetainedDirectoryTombstone] {
        &self.acknowledged_tombstones
    }

    /// Reconnect a healthy slot using the durable operation and the slot's
    /// verified receipt. The replacement boot starts a new output stream.
    pub(crate) fn attachment_identity(
        &self,
        agent_id: &AgentId,
    ) -> Option<HostedAttachmentIdentity> {
        let (_, outcome) = self
            .outcomes
            .iter()
            .find(|(position, _)| &position.id == agent_id)?;
        let AgentReopenOutcome::Reopened(slot) = outcome else {
            return None;
        };
        Some(self.reopened_attachment(slot))
    }

    // formal: blocked — Construct attachments from the exact selected verified slots. | Agent and Wire representations | cma_operation_runner::fenced_timeout::revive_rules::revive_reopened_roster selects every matching receipt in original order. | sandbox::worker::lifecycle::reopen_owned::tests::retained_publication_preserves_the_original_conversation_and_output_position
    pub(crate) fn revive_attachments(
        &self,
        agents: &[Agent],
    ) -> Vec<(AgentId, HostedAttachmentIdentity)> {
        let receipts = self
            .outcomes
            .iter()
            .map(|(position, outcome)| {
                let slot = match outcome {
                    AgentReopenOutcome::Reopened(slot) => Some(slot),
                    AgentReopenOutcome::AgentFault(_) => None,
                };
                (position.id.as_str(), slot)
            })
            .collect::<Vec<_>>();
        let agent_ids = agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect::<Vec<_>>();
        revive_reopened_roster(&agent_ids, &receipts)
            .into_iter()
            .map(|(index, slot)| (agents[index].id.clone(), self.reopened_attachment(slot)))
            .collect()
    }

    // formal: no decision — Copy the selected slot and the verified operation and receiver fields.
    fn reopened_attachment(&self, slot: &Reopened) -> HostedAttachmentIdentity {
        HostedAttachmentIdentity {
            runtime: self.runtime.clone(),
            slot: slot.agent_id.clone(),
            authority_fence: self.authority_fence,
            boot_id: self.boot_id.clone(),
            rt_op_id: self.rt_op_id.clone(),
            conversation_id: slot.conversation_id.clone(),
            stream_id: None,
        }
    }
}

impl DispatchedRetainedReopen {
    /// The caller reads custody and children in the same guarded session that
    /// publishes the outcome. The successful runtime receipt covers its exact
    /// requested tombstones, including paths superseded by other incarnations.
    pub(crate) fn verify_publication(
        self,
        authority: &ReopenAuthority<'_>,
        current_runtime: &RuntimeHandle,
        current_agents: &[Agent],
    ) -> Result<VerifiedRetainedReopen> {
        let (batch, runtime, response) = self.into_parts();
        if runtime != *current_runtime {
            return Err(AdapterError::Rejected(
                "retained reopen receiver handle changed before publication".into(),
            ));
        }
        let acknowledged_tombstones = batch.request().request.pending_dir_tombstones.clone();
        let outcomes = batch.verify(authority, &response)?;
        let paused = current_agents
            .iter()
            .filter(|agent| agent.status == AgentStatus::Paused)
            .map(|agent| (&agent.id, agent))
            .collect::<BTreeMap<_, _>>();
        let positions = outcomes
            .iter()
            .map(|(position, _)| {
                let planned = ReviveParticipant {
                    id: position.id.as_str(),
                    owner: position.owner.as_str(),
                    workspace: position.workspace_id.as_str(),
                    worktree: position.worktree_id.as_str(),
                    revision: position.revision,
                    conversation: Some(position.conversation_id.as_str()),
                    sequence: position.last_seq,
                    generation: position.runtime_generation,
                };
                let current = paused.get(&position.id).map(|current| {
                    (
                        current.sandbox_id.as_str(),
                        ReviveParticipant {
                            id: current.id.as_str(),
                            owner: current.owner.as_str(),
                            workspace: current.workspace_id.as_str(),
                            worktree: current.worktree_id.as_str(),
                            revision: current.revision,
                            conversation: current.conversation.conversation_id.as_deref(),
                            sequence: current.conversation.last_seq,
                            generation: current.conversation.runtime_generation,
                        },
                    )
                });
                (planned, current)
            })
            .collect::<Vec<_>>();
        if !revive_participant_roster_matches(&authority.runtime.sandbox_id, paused.len(), &positions) {
            return Err(AdapterError::Rejected(
                "retained reopen participant authority or output position changed".into(),
            ));
        }
        Ok(VerifiedRetainedReopen {
            outcomes,
            acknowledged_tombstones,
            runtime,
            boot_id: authority.runtime.boot_id.clone(),
            authority_fence: response.authority_fence,
            rt_op_id: response.receipt.rt_op_id.clone(),
        })
    }
}
