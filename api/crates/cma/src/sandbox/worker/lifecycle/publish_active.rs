//! Verify the batch and its participant positions inside the publication transaction.

use cma_operation_runner::fenced_timeout::revive_rules::{
    retained_reopen_paused, retained_reopen_paused_lookup, retained_reopen_publication,
    revive_reopened_roster,
    revive_reopened_slot, ReopenPublication, ReopenPublicationStep,
};
use layer2_core::sandbox::Agent;
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::{AgentReopenOutcome, Reopened, RetainedDirectoryTombstone};
use layer3_adapter::{AdapterError, Result, RuntimeHandle};

use super::conversations::DispatchedRetainedReopen;
use super::reopen_owned::{agent_publication_position, ReopenAuthority, RetainedAgentPosition};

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
    // formal: no decision — Copy the attachment from the first matching reopened receipt. | cma_operation_runner::fenced_timeout::revive_rules::revive_reopened_slot | sandbox::worker::lifecycle::reopen_owned::tests::retained_publication_preserves_the_original_conversation_and_output_position
    pub(crate) fn attachment_identity(
        &self,
        agent_id: &AgentId,
    ) -> Option<HostedAttachmentIdentity> {
        let receipts = self.reopened_slots();
        let slot = revive_reopened_slot(&receipts, agent_id.as_str())?;
        Some(self.reopened_attachment(slot))
    }

    // formal: no decision — Copy attachments from the selected verified slots in order. | cma_operation_runner::fenced_timeout::revive_rules::revive_reopened_roster | sandbox::worker::lifecycle::reopen_owned::tests::retained_publication_preserves_the_original_conversation_and_output_position
    pub(crate) fn revive_attachments(
        &self,
        agents: &[Agent],
    ) -> Vec<(AgentId, HostedAttachmentIdentity)> {
        let receipts = self.reopened_slots();
        let agent_ids = agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect::<Vec<_>>();
        revive_reopened_roster(&agent_ids, &receipts)
            .into_iter()
            .map(|(index, slot)| (agents[index].id.clone(), self.reopened_attachment(slot)))
            .collect()
    }

    // formal: no decision — Project each outcome variant with its original Agent ID.
    fn reopened_slots(&self) -> Vec<(&str, Option<&Reopened>)> {
        self.outcomes
            .iter()
            .map(|(position, outcome)| {
                let slot = match outcome {
                    AgentReopenOutcome::Reopened(slot) => Some(slot),
                    AgentReopenOutcome::AgentFault(_) => None,
                };
                (position.id.as_str(), slot)
            })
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
    // formal: no decision — Project the exact handle, verified outcomes and final paused roster. | cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_paused | cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_paused_lookup | cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_publication | sandbox::worker::lifecycle::reopen_owned::tests::retained_publication_uses_the_last_paused_row_for_each_agent
    pub(crate) fn verify_publication(
        self,
        authority: &ReopenAuthority<'_>,
        current_runtime: &RuntimeHandle,
        current_agents: &[Agent],
    ) -> Result<VerifiedRetainedReopen> {
        let (batch, runtime, response) = self.into_parts();
        if !matches!(
            retained_reopen_publication::<(), AdapterError>(ReopenPublication::Handle(
                runtime.as_str(),
                current_runtime.as_str(),
            )),
            ReopenPublicationStep::Verify,
        ) {
            return Err(AdapterError::Rejected(
                "retained reopen receiver handle changed before publication".into(),
            ));
        }
        let acknowledged_tombstones = batch.request().request.pending_dir_tombstones.clone();
        let verified = batch.verify(authority, &response);
        let outcomes = match retained_reopen_publication(ReopenPublication::Verified(verified)) {
            ReopenPublicationStep::CheckRoster(outcomes) => outcomes,
            ReopenPublicationStep::InvalidReceipt(error) => return Err(error),
            _ => unreachable!("custody and the receipt have just been checked"),
        };
        let statuses = current_agents
            .iter()
            .map(|agent| agent.status)
            .collect::<Vec<_>>();
        let paused = retained_reopen_paused(&statuses);
        let ids = paused.iter()
            .map(|&index| current_agents[index].id.as_str())
            .collect::<Vec<_>>();
        let requested = outcomes.iter()
            .map(|(position, _)| position.id.as_str())
            .collect::<Vec<_>>();
        let (paused_count, selected) = retained_reopen_paused_lookup(&ids, &requested);
        let positions = outcomes
            .iter()
            .zip(selected)
            .map(|((position, _), selected)| {
                let current = selected.map(|index| {
                    let current = &current_agents[paused[index]];
                    (current.sandbox_id.as_str(), agent_publication_position(current))
                });
                (position.publication_position(), current)
            })
            .collect::<Vec<_>>();
        let material = (
            acknowledged_tombstones,
            runtime,
            authority.runtime.boot_id.clone(),
            response.authority_fence,
            response.receipt.rt_op_id.clone(),
        );
        match retained_reopen_publication::<_, AdapterError>(ReopenPublication::Roster {
            sandbox: &authority.runtime.sandbox_id,
            paused_count,
            positions: &positions,
            material,
        }) {
            ReopenPublicationStep::Publish((
                acknowledged_tombstones,
                runtime,
                boot_id,
                authority_fence,
                rt_op_id,
            )) => Ok(VerifiedRetainedReopen {
                outcomes,
                acknowledged_tombstones,
                runtime,
                boot_id,
                authority_fence,
                rt_op_id,
            }),
            ReopenPublicationStep::ChangedRoster => Err(AdapterError::Rejected(
                "retained reopen participant authority or output position changed".into(),
            )),
            _ => unreachable!("the complete paused roster has been read"),
        }
    }
}
