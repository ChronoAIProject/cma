//! Verify the batch and its participant positions inside the publication transaction.

use std::collections::BTreeMap;

use cma_operation_runner::fenced_timeout::revive_rules::revive_reopened_slot;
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

    // formal: blocked — Collect attachments for the current Agent roster in order. | Aggregate and Wire values | fenced_timeout::revive_rules::revive_reopened_slot selects each receipt from the original outcome roster. | sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contract_tests::revive_replays_a_lost_batch_reply_once_on_two_mib_workers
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
        agents
            .iter()
            .filter_map(|agent| {
                revive_reopened_slot(&receipts, agent.id.as_str())
                    .map(|slot| (agent.id.clone(), self.reopened_attachment(slot)))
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
        if paused.len() != outcomes.len()
            || outcomes.iter().any(|(position, _)| {
                paused.get(&position.id).is_none_or(|current| {
                    current.sandbox_id.as_str() != authority.runtime.sandbox_id
                        || !position.matches(current)
                })
            })
        {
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
