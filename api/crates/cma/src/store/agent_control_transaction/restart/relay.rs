//! Qualify the provider relay predecessor under the admitted Restart.

use super::plan::{
    PinnedRestartDispatch, ACTIVE_RESTART_RELAY_PREDECESSOR, PINNED_RESTART_DISPATCH,
    SETTLED_RESTART_DISPATCH,
};
use super::ACTIVE_RESTART_FIELD;
use crate::{
    sandbox::agent_process_proof::DurableAgentControlReceipt,
    store::sandbox_mongo::{signed, MongoSandboxStore},
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{AgentRestartAcceptance, AgentRestartSource, AgentStartupReady, SandboxStoreError},
    Agent, Worktree,
};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::{wire::v4::MutationProvenance, AgentOpenRequest};
use mongodb::bson::{doc, Bson, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RestartRelayPredecessor {
    pub(crate) effect_id: String,
    pub(crate) request_sha256: String,
    pub(crate) conversation_id: String,
    pub(crate) boot_id: String,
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
            decode_field(&row, "op_lease")?.ok_or(SandboxStoreError::Conflict)?;
        let Some(dispatch): Option<PinnedRestartDispatch> =
            decode_field(&row, PINNED_RESTART_DISPATCH)?
        else {
            return Ok(None);
        };
        let accepted: AgentRestartAcceptance =
            decode_field(&row, ACTIVE_RESTART_FIELD)?.ok_or(SandboxStoreError::Conflict)?;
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
        Ok(
            decode_field::<RestartRelayPredecessor>(&row, ACTIVE_RESTART_RELAY_PREDECESSOR)?
                .filter(|predecessor| {
                    predecessor.effect_id != successor.operation_id
                        && predecessor.conversation_id == source.conversation_id
                        && predecessor.boot_id == runtime.boot_id
                }),
        )
    }
}

fn decode_field<T: DeserializeOwned>(
    row: &Document,
    field: &str,
) -> Result<Option<T>, SandboxStoreError> {
    row.get(field)
        .filter(|value| **value != Bson::Null)
        .cloned()
        .map(mongodb::bson::deserialize_from_bson)
        .transpose()
        .map_err(|error| SandboxStoreError::Corrupt(format!("invalid {field}: {error}")))
}

pub(super) fn relay_predecessor(
    row: &Document,
    agent: &Agent,
    worktree: &Worktree,
    source: &AgentRestartSource,
) -> Result<Option<RestartRelayPredecessor>, SandboxStoreError> {
    let runtime = &source.stop.runtime;
    let conversation = source.conversation_id.as_str();
    let matches_runtime = |provenance: &MutationProvenance| {
        provenance.originating_fence > 0
            && provenance.runtime.sandbox_id == runtime.sandbox_id.as_str()
            && provenance.runtime.generation == runtime.generation
            && provenance.runtime.home_identity == runtime.home_identity
            && provenance.runtime.boot_id == runtime.boot_id
            && provenance.workspace_id.as_deref() == Some(agent.workspace_id.as_str())
    };

    let identity = if let Some(dispatch) =
        decode_field::<PinnedRestartDispatch>(row, SETTLED_RESTART_DISPATCH)?
    {
        let finality = decode_field::<DurableAgentControlReceipt>(row, "agent_restart_finality")?;
        let Some(DurableAgentControlReceipt::Restart {
            provenance,
            response,
        }) = finality
        else {
            return Ok(None);
        };
        let effect = DeterministicKeyTree::new(
            agent.id.as_str(),
            &dispatch.operation_id,
            provenance.originating_fence,
        )
        .supervisor_operation_key("restart_agent");
        let dispatched_conversation: &str = dispatch.payload.agent.conversation_id.0.as_ref();
        if !matches_runtime(&provenance)
            || provenance != dispatch.provenance
            || dispatch.write_fence >= source.stop.originating_fence
            || dispatch.operation_id.is_empty()
            || dispatch.payload.rt_op_id != effect.as_str()
            || dispatch.payload.agent.agent_id.as_str() != agent.id.as_str()
            || dispatched_conversation != conversation
            || dispatch.attachment.operation_id != effect.as_str()
            || dispatch.attachment.options.slot.as_str() != agent.id.as_str()
            || dispatch.attachment.resume_conversation.as_deref() != Some(conversation)
            || !dispatch.attachment.has_valid_sha256()
            || !layer2_core::profiles::content_digest(&dispatch.payload)
                .is_ok_and(|digest| digest == dispatch.payload_sha256)
            || DurableAgentControlReceipt::restart(&dispatch.request(), response).is_err()
        {
            return Ok(None);
        }
        (
            dispatch.payload.rt_op_id,
            dispatch.attachment.request_sha256,
        )
    } else {
        let Some(witness) = decode_field::<Document>(row, "startup_ready_receipt")? else {
            return Ok(None);
        };
        let Some(proof) = decode_field::<AgentStartupReady>(&witness, "proof")? else {
            return Ok(None);
        };
        let Some(provenance) = decode_field::<MutationProvenance>(&witness, "open_provenance")?
        else {
            return Ok(None);
        };
        let operation_id = witness.get_str("operation_id").unwrap_or_default();
        let effect = DeterministicKeyTree::new(
            agent.id.as_str(),
            operation_id,
            provenance.originating_fence,
        )
        .supervisor_operation_key("open_agent_complete");
        if !matches_runtime(&provenance)
            || operation_id.is_empty()
            || witness
                .get_i64("originating_fence")
                .ok()
                .and_then(|value| u64::try_from(value).ok())
                != Some(provenance.originating_fence)
            || proof.authority_fence < provenance.originating_fence
            || proof.authority_fence >= source.stop.originating_fence
            || witness.get_str("agent_created_at").ok() != Some(agent.created_at.as_str())
            || proof.agent_id != agent.id
            || proof.effect_key != effect.as_str()
            || proof.conversation_id != conversation
            || proof.worktree_path != worktree.path
            || proof.worktree_branch != worktree.branch
            || proof.worktree_base_commit != worktree.base_commit
            || witness.get_str("open_request_sha256").ok()
                != Some(proof.open_request_sha256.as_str())
            || proof.open_request_sha256.len() != 64
            || !proof
                .open_request_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Ok(None);
        }
        (proof.effect_key, proof.open_request_sha256)
    };

    Ok(Some(RestartRelayPredecessor {
        effect_id: identity.0,
        request_sha256: identity.1,
        conversation_id: conversation.to_owned(),
        boot_id: runtime.boot_id.clone(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_log_segments::mongo_tests::fixtures;
    use layer2_core::sandbox::{store::AgentStopReceipt, WorktreeStatus};
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, ReopenAgent, Reopened, RestartAgentPayload, RestartAgentReceipt,
        RestartAgentResponse, RuntimeIdentity,
    };
    use layer3_adapter::{AgentSlot, RuntimeOptions};

    #[test]
    fn relay_predecessor_prefers_the_last_completed_restart_and_requires_its_boot() {
        let agent = fixtures::agent();
        let worktree = Worktree {
            id: agent.worktree_id.clone(),
            agent_id: Some(agent.id.clone()),
            workspace_id: agent.workspace_id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            owner: agent.owner.clone(),
            name: "wt-1".into(),
            path: "/home/cma/project/.worktrees/wt-1".into(),
            branch: "cma/wt-1".into(),
            base_commit: "f".repeat(40),
            status: WorktreeStatus::Ready,
            revision: 4,
        };
        let runtime = AgentRuntimeLineage {
            sandbox_id: agent.sandbox_id.clone(),
            generation: 3,
            home_identity: "a".repeat(43),
            boot_id: "b".repeat(32),
        };
        let source = AgentRestartSource {
            conversation_id: "retained-conversation".into(),
            stop: AgentStopReceipt {
                agent_id: agent.id.clone(),
                workspace_id: agent.workspace_id.clone(),
                runtime: runtime.clone(),
                operation_id: "current-stop".into(),
                originating_fence: 22,
                completed_at: agent.updated_at.clone(),
            },
            worktree_revision: worktree.revision,
            workspace_revision: 1,
            sandbox_revision: 1,
        };
        let startup_provenance = MutationProvenance {
            originating_fence: 3,
            runtime: RuntimeIdentity {
                sandbox_id: runtime.sandbox_id.to_string(),
                generation: runtime.generation,
                home_identity: runtime.home_identity.clone(),
                boot_id: runtime.boot_id.clone(),
            },
            workspace_id: Some(agent.workspace_id.to_string()),
        };
        let startup_key = DeterministicKeyTree::new(agent.id.as_str(), "startup", 3)
            .supervisor_operation_key("open_agent_complete")
            .to_string();
        let startup_proof = AgentStartupReady {
            agent_id: agent.id.clone(),
            effect_key: startup_key.clone(),
            open_request_sha256: "4".repeat(64),
            authority_fence: 4,
            runtime_generation: 3,
            conversation_id: source.conversation_id.clone(),
            worktree_path: worktree.path.clone(),
            worktree_branch: worktree.branch.clone(),
            worktree_base_commit: worktree.base_commit.clone(),
        };
        let mut row = doc! {"startup_ready_receipt": {
            "operation_id": "startup",
            "originating_fence": 3_i64,
            "agent_created_at": &agent.created_at,
            "open_request_sha256": &startup_proof.open_request_sha256,
            "proof": mongodb::bson::serialize_to_bson(&startup_proof).unwrap(),
            "open_provenance": mongodb::bson::serialize_to_bson(&startup_provenance).unwrap(),
        }};
        let predecessor = || RestartRelayPredecessor {
            effect_id: startup_key.clone(),
            request_sha256: startup_proof.open_request_sha256.clone(),
            conversation_id: source.conversation_id.clone(),
            boot_id: runtime.boot_id.clone(),
        };
        assert_eq!(
            relay_predecessor(&row, &agent, &worktree, &source).unwrap(),
            Some(predecessor())
        );

        let operation_id = "previous-restart";
        let effect = DeterministicKeyTree::new(agent.id.as_str(), operation_id, 18)
            .supervisor_operation_key("restart_agent")
            .to_string();
        let slot = AgentSlot::new(agent.id.as_str());
        let conversation_id = layer3_adapter::ConversationId::new(source.conversation_id.clone());
        let payload = RestartAgentPayload {
            rt_op_id: effect.clone(),
            agent: ReopenAgent {
                agent_id: slot.clone(),
                conversation_id: conversation_id.clone(),
                cwd: worktree.path.clone(),
                home: "/home/cma/.cma/agents/fixture/home".into(),
                launch: AgentProcessPlan {
                    program: "fixture".into(),
                    args: Vec::new(),
                    env: Default::default(),
                },
            },
        };
        let dispatch = PinnedRestartDispatch {
            operation_id: operation_id.into(),
            write_fence: 19,
            payload_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
            payload,
            provenance: MutationProvenance {
                originating_fence: 18,
                ..startup_provenance
            },
            attachment: AgentOpenRequest::new(
                effect.clone(),
                RuntimeOptions {
                    slot: slot.clone(),
                    ..RuntimeOptions::default()
                },
                Some(source.conversation_id.clone()),
            ),
            stream_id: None,
        };
        let response = RestartAgentResponse {
            authority_fence: 19,
            receipt: RestartAgentReceipt {
                rt_op_id: effect.clone(),
                reopened: Reopened {
                    agent_id: slot,
                    conversation_id,
                },
            },
        };
        let finality = DurableAgentControlReceipt::restart(&dispatch.request(), response).unwrap();
        row.insert(
            SETTLED_RESTART_DISPATCH,
            mongodb::bson::serialize_to_bson(&dispatch).unwrap(),
        );
        row.insert(
            "agent_restart_finality",
            mongodb::bson::serialize_to_bson(&finality).unwrap(),
        );
        assert_eq!(
            relay_predecessor(&row, &agent, &worktree, &source).unwrap(),
            Some(RestartRelayPredecessor {
                effect_id: effect,
                request_sha256: dispatch.attachment.request_sha256,
                ..predecessor()
            })
        );

        row.get_document_mut("agent_restart_finality")
            .unwrap()
            .get_document_mut("provenance")
            .unwrap()
            .get_document_mut("runtime")
            .unwrap()
            .insert("boot_id", "c".repeat(32));
        assert_eq!(
            relay_predecessor(&row, &agent, &worktree, &source).unwrap(),
            None
        );
    }
}
