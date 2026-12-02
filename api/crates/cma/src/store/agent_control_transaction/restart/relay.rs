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
        read_relay_predecessor(&row, agent, successor)
    }
}

fn read_relay_predecessor(
    row: &Document,
    agent: &Agent,
    successor: &AgentOpenRequest,
) -> Result<Option<RestartRelayPredecessor>, SandboxStoreError> {
    let lease: ActiveOpLease = decode_field(row, "op_lease")?.ok_or(SandboxStoreError::Conflict)?;
    let Some(dispatch): Option<PinnedRestartDispatch> = decode_field(row, PINNED_RESTART_DISPATCH)?
    else {
        return Ok(None);
    };
    let accepted: AgentRestartAcceptance =
        decode_field(row, ACTIVE_RESTART_FIELD)?.ok_or(SandboxStoreError::Conflict)?;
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
        || accepted.revision == 0
        || accepted.revision > agent.revision
        || Some(accepted.next_incarnation)
            != agent
                .conversation
                .runtime_generation
                .and_then(|generation| generation.checked_add(1))
        || source.stop.agent_id != agent.id
        || source.stop.workspace_id != agent.workspace_id
        || source.stop.operation_id.is_empty()
        || source.stop.operation_id != accepted.predecessor_stop_operation
        || source.stop.originating_fence == 0
        || source.stop.originating_fence >= lease.originating_fence()
        || successor.resume_conversation.as_deref() != Some(source.conversation_id.as_str())
        || crate::store::agents::read_agent(row)? != *agent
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
        decode_field::<RestartRelayPredecessor>(row, ACTIVE_RESTART_RELAY_PREDECESSOR)?.filter(
            |predecessor| {
                predecessor.effect_id != successor.operation_id
                    && predecessor.conversation_id == source.conversation_id
                    && predecessor.boot_id == runtime.boot_id
            },
        ),
    )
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
mod tests;
