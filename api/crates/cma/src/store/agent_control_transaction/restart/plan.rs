use super::*;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::store::{
    agent_control_lineage::matches_retained_runtime,
    agent_control_receipt::read_owner_stop_acknowledgement,
};
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use layer2_core::sandbox::{
    lifecycle::OpExecPhase,
    store::{AgentRuntimeLineage, AgentStopReceipt},
    AgentLogEntry, AgentStopReason, SandboxStatus, WorkspaceStatus,
};
use layer3_adapter::wire::v4::{MutationProvenance, RestartAgentPayload, RestartAgentRequest};
use layer3_adapter::AgentOpenRequest;
use mongodb::bson::Document;
use serde::{Deserialize, Serialize};

pub(in crate::store) const PINNED_RESTART_DISPATCH: &str = "agent_restart_dispatch";
pub(in crate::store) const SETTLED_RESTART_DISPATCH: &str = "agent_restart_open_qualification";
pub(in crate::store) const ACTIVE_RESTART_STREAM: &str = "control_restart_stream_v1";
pub(in crate::store) const ACTIVE_RESTART_RELAY_PREDECESSOR: &str =
    "control_restart_relay_predecessor";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PinnedRestartDispatch {
    pub(crate) operation_id: String,
    pub(crate) write_fence: u64,
    pub(crate) payload_sha256: String,
    pub(crate) payload: RestartAgentPayload,
    pub(crate) provenance: MutationProvenance,
    pub(crate) attachment: AgentOpenRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stream_id: Option<uuid::Uuid>,
}

impl PinnedRestartDispatch {
    pub(crate) fn request(&self) -> RestartAgentRequest {
        RestartAgentRequest::new_v4(
            self.write_fence,
            self.payload.clone(),
            self.provenance.clone(),
        )
    }

    pub(super) fn matches(&self, agent: &Agent, lease: &ActiveOpLease) -> bool {
        let conversation_id: &str = self.payload.agent.conversation_id.0.as_ref();
        self.operation_id == lease.op_id
            && self.write_fence >= lease.originating_fence()
            && self.write_fence <= lease.op_fence
            && self.provenance.originating_fence == lease.originating_fence()
            && self.provenance.runtime.sandbox_id == agent.sandbox_id.as_str()
            && self.provenance.workspace_id.as_deref() == Some(agent.workspace_id.as_str())
            && self.payload.agent.agent_id.as_str() == agent.id.as_str()
            && Some(conversation_id) == agent.conversation.conversation_id.as_deref()
            && self.payload.rt_op_id
                == lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("restart_agent")
                    .as_str()
            && self.attachment.operation_id == self.payload.rt_op_id
            && self.attachment.options.slot == self.payload.agent.agent_id
            && self.attachment.resume_conversation.as_deref() == Some(conversation_id)
            && self.attachment.has_valid_sha256()
            && self.stream_id.is_none_or(|id| !id.is_nil())
            && layer2_core::profiles::content_digest(&self.payload)
                .is_ok_and(|digest| digest == self.payload_sha256)
    }
}

impl MongoSandboxStore {
    pub(crate) async fn pin_scoped_restart_dispatch(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        request: RestartAgentRequest,
        attachment: AgentOpenRequest,
    ) -> Result<Option<PinnedRestartDispatch>, SandboxStoreError> {
        let fail = |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        if lease.op_kind != MajorOpKind::RestartAgent
            || lease.phase != OpExecPhase::Executing
            || request.authority_fence != lease.op_fence
            || request.request.agent.agent_id.as_str() != agent.id.as_str()
            || attachment.options.slot != request.request.agent.agent_id
        {
            return Err(SandboxStoreError::Conflict);
        }
        let provenance = request.provenance.ok_or(SandboxStoreError::Conflict)?;
        let mut tx = self.client.start_session().await.map_err(fail)?;
        start_transaction(&mut tx).await.map_err(fail)?;
        if check_fence(&self.agents, &mut tx, agent.id.as_str(), lease.op_fence)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            != FenceCheck::Current
        {
            tx.abort_guarded().await.map_err(fail)?;
            return Ok(None);
        }
        self.fence_agent_effect_transaction(&agent.id, &mut tx)
            .await
            .map_err(crate::store::agent_ownership::FenceError::into_store)?;
        let revision =
            signed(agent.revision, "Restart Agent revision").map_err(SandboxStoreError::Corrupt)?;
        let lease_record = record_bson(lease).map_err(SandboxStoreError::Corrupt)?;
        let custody = doc! {
            "_id": agent.id.as_str(), "revision": revision, "status": "restarting",
            "owner": agent.owner.as_str(), "op_lease": &lease_record,
            "$expr": {"$and": [
                {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
            ]},
        };
        let Some(row) = self
            .agents
            .find_one(custody.clone())
            .session(&mut tx)
            .await
            .map_err(fail)?
        else {
            tx.abort_guarded().await.map_err(fail)?;
            return Ok(None);
        };
        let existing = row.get(PINNED_RESTART_DISPATCH);
        let mut pinned = match existing {
            Some(value) => {
                mongodb::bson::deserialize_from_bson::<PinnedRestartDispatch>(value.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
            }
            None => PinnedRestartDispatch {
                operation_id: lease.op_id.clone(),
                write_fence: lease.op_fence,
                payload_sha256: layer2_core::profiles::content_digest(&request.request)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
                payload: request.request,
                provenance: provenance.clone(),
                attachment,
                stream_id: row
                    .get(ACTIVE_RESTART_STREAM)
                    .map(|value| mongodb::bson::deserialize_from_bson(value.clone()))
                    .transpose()
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                    .flatten(),
            },
        };
        if pinned.provenance != provenance || !pinned.matches(agent, lease) {
            tx.abort_guarded().await.map_err(fail)?;
            return Err(SandboxStoreError::Conflict);
        }
        pinned.write_fence = lease.op_fence;
        let stored = record_bson(&pinned).map_err(SandboxStoreError::Corrupt)?;
        let mut predicate: Document = custody.clone();
        predicate.remove("_id");
        predicate.remove("status");
        let result = transition_with_fence_where(
            &self.agents,
            &mut tx,
            agent.id.as_str(),
            lease.op_fence,
            "restarting",
            predicate,
            doc! {"$set": {
                (PINNED_RESTART_DISPATCH): &stored,
            }},
        )
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        if result != TransitionOutcome::Applied {
            tx.abort_guarded().await.map_err(fail)?;
            return Ok(None);
        }
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => Ok(Some(pinned)),
            CommitOutcome::Unknown(error) => {
                let mut filter = custody;
                filter.insert(PINNED_RESTART_DISPATCH, stored);
                if self
                    .agents
                    .find_one(filter)
                    .projection(doc! {"_id": 1})
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(fail)?
                    .is_some()
                {
                    Ok(Some(pinned))
                } else {
                    Err(fail(error))
                }
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(fail(error)),
        }
    }
}

pub(super) fn retained_stream(
    row: &Document,
    agent: &Agent,
) -> Result<Option<uuid::Uuid>, SandboxStoreError> {
    let checkpoint = crate::store::agent_conversation_store::checkpoint::read(row)?;
    let Some(output) = checkpoint
        .filter(|checkpoint| {
            Some(checkpoint.runtime_generation) == agent.conversation.runtime_generation
                && Some(checkpoint.native_conversation_id.as_str())
                    == agent.conversation.conversation_id.as_deref()
                && checkpoint.after_seq <= agent.conversation.last_seq
        })
        .and_then(|checkpoint| checkpoint.output)
    else {
        return Ok(None);
    };
    uuid::Uuid::parse_str(&output.stream_id)
        .ok()
        .filter(|id| !id.is_nil() && id.to_string() == output.stream_id)
        .map(Some)
        .ok_or_else(|| SandboxStoreError::Corrupt("invalid retained Restart stream".into()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackReservation {
    operation_id: String,
    originating_fence: u64,
    write_fence: u64,
    authority_fence: u64,
    action_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackStopFinality {
    reservation: RollbackReservation,
    receipt: DurableAgentControlReceipt,
    conversation_id: String,
    completed_at: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettledRestart {
    operation_id: String,
    op_fence: u64,
    observation_generation: u64,
}

/// Qualify the zero-process receipt issued at the higher rollback authority.
pub(in crate::store) fn read_rollback_stop_evidence(
    row: &Document,
    agent: &Agent,
) -> Result<Option<(AgentStopReceipt, DurableAgentControlReceipt)>, SandboxStoreError> {
    let Some(value) = row.get(ROLLBACK_STOP_FINALITY) else {
        return Ok(None);
    };
    let conflict = || SandboxStoreError::Conflict;
    let witness: RollbackStopFinality = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let lease: ActiveOpLease =
        mongodb::bson::deserialize_from_bson(row.get("op_lease").ok_or_else(conflict)?.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let settled: SettledRestart = mongodb::bson::deserialize_from_bson(
        row.get("agent_settled_operation")
            .ok_or_else(conflict)?
            .clone(),
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let DurableAgentControlReceipt::Stop {
        provenance,
        response,
    } = &witness.receipt
    else {
        return Err(conflict());
    };
    let reservation = &witness.reservation;
    let runtime = &provenance.runtime;
    let action = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key(restart_publication::RESTART_ROLLBACK_STOP);
    if agent.status != AgentStatus::Stopped
        || agent.stop_reason != Some(AgentStopReason::Owner)
        || agent.requested_stop_reason.is_some()
        || agent.operation_lease().is_some()
        || agent.operation_fence() != lease.op_fence
        || agent.stopped_at.as_deref() != Some(witness.completed_at.as_str())
        || layer2_core::seconds_from_rfc3339(&witness.completed_at).is_none()
        || witness.conversation_id.trim().is_empty()
        || agent.conversation.conversation_id.as_deref() != Some(witness.conversation_id.as_str())
        || lease.op_kind != MajorOpKind::RestartAgent
        || lease.phase != OpExecPhase::FencingRollback
        || lease.op_id.is_empty()
        || lease.originating_fence() == 0
        || reservation.operation_id != lease.op_id
        || reservation.originating_fence != lease.originating_fence()
        || reservation.write_fence < reservation.originating_fence
        || reservation.write_fence.checked_add(1) != Some(reservation.authority_fence)
        || reservation.authority_fence != lease.op_fence
        || reservation.action_key != action.as_str()
        || settled.operation_id != lease.op_id
        || settled.op_fence != lease.op_fence
        || settled.observation_generation == 0
        || settled.observation_generation > agent.revision
        || response.authority_fence != reservation.authority_fence
        || response.receipt.rt_op_id != action.as_str()
        || response.receipt.slot.as_str() != agent.id.as_str()
        || response.receipt.live_processes != 0
        || provenance.originating_fence != reservation.originating_fence
        || provenance.workspace_id.as_deref() != Some(agent.workspace_id.as_str())
        || runtime.sandbox_id != agent.sandbox_id.as_str()
        || runtime.generation == 0
        || runtime.boot_id.is_empty()
        || runtime.home_identity.is_empty()
    {
        return Err(conflict());
    }
    Ok(Some((
        AgentStopReceipt {
            agent_id: agent.id.clone(),
            workspace_id: agent.workspace_id.clone(),
            runtime: AgentRuntimeLineage {
                sandbox_id: agent.sandbox_id.clone(),
                generation: runtime.generation,
                boot_id: runtime.boot_id.clone(),
                home_identity: runtime.home_identity.clone(),
            },
            operation_id: lease.op_id,
            originating_fence: reservation.originating_fence,
            completed_at: witness.completed_at,
        },
        witness.receipt,
    )))
}

pub(super) fn plan(
    current: &ControlSnapshot,
    request: &AgentRestartRequest,
) -> Result<(Agent, AgentRestartAcceptance, Vec<AgentLogEntry>), AgentControlStoreError> {
    let source = request
        .observed_process
        .as_ref()
        .ok_or(AgentControlStoreError::Conflict)?;
    let agent = &current.agent;
    let sandbox = &current.sandbox;
    let stored = if current.row.contains_key(OWNER_STOP_ACKNOWLEDGEMENT) {
        read_owner_stop_acknowledgement(&current.row, agent)
            .map(|evidence| evidence.map(|evidence| evidence.stop))
    } else {
        read_rollback_stop_evidence(&current.row, agent)
            .map(|evidence| evidence.map(|(stop, _)| stop))
    }
    .map_err(|error| match error {
        SandboxStoreError::Conflict => AgentControlStoreError::Conflict,
        other => store_error(other),
    })?
    .ok_or(AgentControlStoreError::RestartEvidenceRequired)?;
    if request.target.expected_status != AgentStatus::Stopped
        || agent.revision != request.target.expected_revision
        || current.workspace.status != WorkspaceStatus::Ready
        || sandbox.status != SandboxStatus::Active
        || !sandbox.credential.delivered
        || sandbox.in_flight_operation().is_some()
        || sandbox.lifecycle.checkpoint_capture.is_some()
        || !matches_retained_runtime(sandbox, &source.stop.runtime)
        || current.worktree.revision != source.worktree_revision
        || current.workspace.revision != source.workspace_revision
        || sandbox.revision != source.sandbox_revision
        || agent.conversation.conversation_id.as_ref() != Some(&source.conversation_id)
        || stored != source.stop
    {
        return Err(AgentControlStoreError::Conflict);
    }
    let next_incarnation = agent
        .conversation
        .runtime_generation
        .and_then(|generation| generation.checked_add(1))
        .ok_or(AgentControlStoreError::Conflict)?;
    if agent
        .conversation
        .first_message
        .as_ref()
        .is_some_and(|first| !first.is_terminal())
    {
        return Err(AgentControlStoreError::RestartTurnUnsettled);
    }
    let (mut next, interruption) = agent
        .plan_owner_restart(&current.worktree, request.requested_at.clone())
        .map_err(|_| {
            if agent.conversation.active_turn.is_some() {
                AgentControlStoreError::RestartTurnUnsettled
            } else {
                AgentControlStoreError::Conflict
            }
        })?;
    let mut logs = interruption
        .into_iter()
        .map(|kind| AgentLogEntry {
            agent_id: next.id.clone(),
            seq: next.conversation.last_seq,
            appended_at: request.requested_at.clone(),
            kind,
        })
        .collect();
    crate::store::agent_conversation_store::checkpoint::finish_published_text(
        &current.row,
        agent,
        &mut next,
        &mut logs,
    )
    .map_err(store_error)?;
    // The acceptance reserves the successor; Ready advances the Agent log and
    // the published conversation generation together after verified attachment.
    let acceptance = AgentRestartAcceptance {
        operation_id: receipts::operation_id(&request.claim),
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
        revision: next.revision,
        accepted_at: request.requested_at.clone(),
        source: Some(source.clone()),
        next_incarnation,
        predecessor_stop_operation: source.stop.operation_id.clone(),
    };
    Ok((next, acceptance, logs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_conversation_store::checkpoint;
    use crate::store::agent_log_segments::mongo_tests::fixtures;
    use layer2_core::sandbox::{store::AgentMessageCheckpoint, AgentUpdateOutcome};
    use layer3_adapter::RuntimeOutputSource;

    #[test]
    fn restart_collects_stream_only_from_the_retained_conversation_generation() {
        let mut agent = fixtures::agent();
        agent.conversation.conversation_id = Some("retained-conversation".into());
        agent.conversation.runtime_generation = Some(7);
        let stream = uuid::Uuid::parse_str("93111111-1111-4111-8111-111111111111").unwrap();
        let checkpoint = AgentMessageCheckpoint {
            version: 1,
            update_id: "93111111-1111-4111-8111-111111111112".into(),
            update_fingerprint: "a".repeat(64),
            native_conversation_id: "retained-conversation".into(),
            runtime_generation: 7,
            active_turn: None,
            after_seq: agent.conversation.last_seq,
            assembly: Default::default(),
            outcome: AgentUpdateOutcome {
                appended: vec![],
                turn_closed: false,
            },
            output: Some(RuntimeOutputSource {
                stream_id: stream.to_string(),
                cursor: 3,
                native_conversation_id: "retained-conversation".into(),
                payload_sha256: "b".repeat(64),
            }),
        };
        let mut row = Document::new();
        checkpoint::set_field(&mut row, &checkpoint).unwrap();
        assert_eq!(retained_stream(&row, &agent).unwrap(), Some(stream));
        agent.conversation.runtime_generation = Some(8);
        assert_eq!(retained_stream(&row, &agent).unwrap(), None);
        agent.conversation.runtime_generation = Some(7);
        agent.conversation.conversation_id = Some("replacement-conversation".into());
        assert_eq!(retained_stream(&row, &agent).unwrap(), None);
    }
}
