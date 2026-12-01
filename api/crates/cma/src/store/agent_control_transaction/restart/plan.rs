use super::*;
use crate::store::{
    agent_control_lineage::matches_retained_runtime,
    agent_control_receipt::read_owner_stop_acknowledgement,
};
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use layer2_core::sandbox::{SandboxStatus, WorkspaceStatus};
use layer3_adapter::wire::v4::{MutationProvenance, RestartAgentPayload, RestartAgentRequest};
use layer3_adapter::AgentOpenRequest;
use mongodb::bson::Document;
use serde::{Deserialize, Serialize};

pub(in crate::store) const PINNED_RESTART_DISPATCH: &str = "agent_restart_dispatch";
pub(in crate::store) const SETTLED_RESTART_DISPATCH: &str = "agent_restart_open_qualification";
pub(in crate::store) const ACTIVE_RESTART_STREAM: &str = "control_restart_stream_v1";
pub(in crate::store) const ACTIVE_RESTART_RELAY_PREDECESSOR: &str =
    "control_restart_relay_predecessor";

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RestartRelayPredecessor {
    pub(crate) effect_id: String,
    pub(crate) request_sha256: String,
    pub(crate) conversation_id: String,
    pub(crate) boot_id: String,
}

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

    fn matches(&self, agent: &Agent, lease: &ActiveOpLease) -> bool {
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
            && self.attachment.resume_conversation.as_deref() == Some(conversation_id)
            && self.attachment.has_valid_sha256()
            && self.stream_id.is_none_or(|id| !id.is_nil())
            && layer2_core::profiles::content_digest(&self.payload)
                .is_ok_and(|digest| digest == self.payload_sha256)
    }
}

impl MongoSandboxStore {
    /// Read the original relay identity only for the successor dispatch admitted
    /// by the live Restart. The caller keeps the same transaction for relay writes.
    #[allow(dead_code, reason = "consumed by the provider relay cutover")]
    pub(crate) async fn restart_relay_predecessor(
        &self,
        session: &mut mongodb::ClientSession,
        agent: &Agent,
        successor: &AgentOpenRequest,
        fence: u64,
    ) -> Result<Option<RestartRelayPredecessor>, SandboxStoreError> {
        use layer2_core::sandbox::lifecycle::OpExecPhase;

        let revision =
            signed(agent.revision, "Restart Agent revision").map_err(SandboxStoreError::Corrupt)?;
        let fence = signed(fence, "Restart custody fence").map_err(SandboxStoreError::Corrupt)?;
        let Some(row) = self.agents.find_one(doc! {
            "_id": agent.id.as_str(), "owner": agent.owner.as_str(),
            "sandbox_id": agent.sandbox_id.as_str(), "workspace_id": agent.workspace_id.as_str(),
            "worktree_id": agent.worktree_id.as_str(), "revision": revision, "status": "restarting",
            "op_lease.op_fence": fence,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "channel_history_seal": {"$exists": false},
            "$expr": {"$and": [
                {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
            ]},
        }).session(session).await.map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        let lease: ActiveOpLease =
            receipts::decode_field(&row, "op_lease")?.ok_or(SandboxStoreError::Conflict)?;
        let Some(dispatch): Option<PinnedRestartDispatch> =
            receipts::decode_field(&row, PINNED_RESTART_DISPATCH)?
        else {
            return Ok(None);
        };
        let accepted: AgentRestartAcceptance = receipts::decode_field(&row, ACTIVE_RESTART_FIELD)?
            .ok_or(SandboxStoreError::Conflict)?;
        let source = accepted
            .source
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let runtime = &dispatch.provenance.runtime;
        if lease.op_kind != MajorOpKind::RestartAgent
            || lease.phase != OpExecPhase::Executing
            || accepted.operation_id != lease.op_id
            || accepted.agent_id != agent.id
            || accepted.worktree_id != agent.worktree_id
            || Some(accepted.next_incarnation) != agent.conversation.runtime_generation
            || crate::store::agents::read_agent(&row)? != *agent
            || dispatch.write_fence != lease.op_fence
            || !dispatch.matches(agent, &lease)
            || dispatch.attachment != *successor
            || runtime.sandbox_id != source.stop.runtime.sandbox_id.as_str()
            || runtime.generation != source.stop.runtime.generation
            || runtime.home_identity != source.stop.runtime.home_identity
            || runtime.boot_id != source.stop.runtime.boot_id
        {
            return Ok(None);
        }
        Ok(receipts::decode_field::<RestartRelayPredecessor>(
            &row,
            ACTIVE_RESTART_RELAY_PREDECESSOR,
        )?
        .filter(|predecessor| {
            predecessor.effect_id != successor.operation_id
                && predecessor.conversation_id == source.conversation_id
                && predecessor.boot_id == runtime.boot_id
        }))
    }

    pub(crate) async fn pin_scoped_restart_dispatch(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        request: RestartAgentRequest,
        attachment: AgentOpenRequest,
    ) -> Result<Option<PinnedRestartDispatch>, SandboxStoreError> {
        use layer2_core::sandbox::lifecycle::OpExecPhase;

        let fail = |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        if lease.op_kind != MajorOpKind::RestartAgent
            || lease.phase != OpExecPhase::Executing
            || request.authority_fence != lease.op_fence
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

pub(super) fn plan(
    current: &ControlSnapshot,
    request: &AgentRestartRequest,
) -> Result<(Agent, AgentRestartAcceptance), AgentControlStoreError> {
    let source = request
        .observed_process
        .as_ref()
        .ok_or(AgentControlStoreError::Conflict)?;
    let agent = &current.agent;
    let sandbox = &current.sandbox;
    let stored = read_owner_stop_acknowledgement(&current.row, agent)
        .map_err(store_error)?
        .ok_or(AgentControlStoreError::RestartEvidenceRequired)?;
    if request.target.expected_status != AgentStatus::Stopped
        || agent.revision != request.target.expected_revision
        || current.workspace.status != WorkspaceStatus::Ready
        || sandbox.status != SandboxStatus::Active
        || !sandbox.credential.delivered
        || sandbox.lifecycle.operation.is_some()
        || sandbox.lifecycle.checkpoint_capture.is_some()
        || !matches_retained_runtime(sandbox, &source.stop.runtime)
        || current.worktree.revision != source.worktree_revision
        || current.workspace.revision != source.workspace_revision
        || sandbox.revision != source.sandbox_revision
        || agent.conversation.conversation_id.as_ref() != Some(&source.conversation_id)
        || stored.stop != source.stop
        || stored.conversation_id != source.conversation_id
        || stored.worktree_id != agent.worktree_id
    {
        return Err(AgentControlStoreError::Conflict);
    }
    let next_incarnation = agent
        .conversation
        .runtime_generation
        .and_then(|generation| generation.checked_add(1))
        .ok_or(AgentControlStoreError::Conflict)?;
    if agent.conversation.active_turn.is_some()
        || agent
            .conversation
            .first_message
            .as_ref()
            .is_some_and(|first| !first.is_terminal())
    {
        return Err(AgentControlStoreError::RestartTurnUnsettled);
    }
    let (mut next, interruption) = agent
        .plan_owner_restart(&current.worktree, request.requested_at.clone())
        .map_err(|_| AgentControlStoreError::Conflict)?;
    debug_assert!(interruption.is_none());
    next.status = AgentStatus::Restarting;
    next.work.step = layer2_core::sandbox::AgentWorkStep::None;
    next.conversation.runtime_generation = Some(next_incarnation);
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
    Ok((next, acceptance))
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
