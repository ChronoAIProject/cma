//! Checked reads and live publication input for an Agent message checkpoint.

use std::future::Future;

use layer2_core::{
    sandbox::{
        store::{
            AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
            AgentMessageSnapshot, AgentReopenGuard, SandboxStoreError,
        },
        Agent, AgentUpdateOutcome,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};

pub mod rules;

pub enum Authority {
    Live,
    StaleTurn,
    TurnPolicy,
    Reopen(Box<AgentReopenGuard>),
    Capacity(Box<AgentConversationCapacitySettlement>),
}

// formal: core — Bind the snapshot read to the exact Agent ID. | conversation_message_store::rules::snapshot_key
pub fn snapshot_filter(id: &AgentId) -> Document {
    let (name, value) = rules::snapshot_key(id.as_str());
    doc! { (name): value }
}

// formal: core — Decode the Agent before decoding its checkpoint from the same row. | conversation_message_store::rules::snapshot_reads
pub fn decode_snapshot(
    row: Option<&Document>,
    decode_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<Option<AgentMessageSnapshot>, SandboxStoreError> {
    let Some((agent_row, checkpoint_row)) = rules::snapshot_reads(row) else {
        return Ok(None);
    };
    Ok(Some(AgentMessageSnapshot {
        agent: decode_agent(agent_row.0)?,
        checkpoint: crate::conversation_checkpoint_storage::read(checkpoint_row.0)?,
    }))
}

// formal: core — Read the current Agent and checkpoint together and preserve the driver's unavailable result. | conversation_message_store::rules::snapshot_key | conversation_message_store::rules::snapshot_reads
pub async fn load_snapshot(
    agents: &Collection<Document>,
    id: &AgentId,
    decode_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<Option<AgentMessageSnapshot>, SandboxStoreError> {
    let row = agents
        .find_one(snapshot_filter(id))
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    decode_snapshot(row.as_ref(), decode_agent)
}

// formal: core — Read the same checked snapshot before returning its optional checkpoint. | conversation_message_store::rules::snapshot_reads
pub async fn load_checkpoint(
    agents: &Collection<Document>,
    id: &AgentId,
    decode_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
    Ok(load_snapshot(agents, id, decode_agent)
        .await?
        .and_then(|snapshot| snapshot.checkpoint))
}

// formal: no decision — Forward the caller's update to the checkpoint port with live authority.
pub fn commit_live<F, Fut>(
    current: Agent,
    previous: Option<AgentMessageCheckpoint>,
    next: AgentMessageCheckpoint,
    mutation: Option<AgentConversationMutation>,
    commit: F,
) -> Fut
where
    F: FnOnce(
        Agent,
        Option<AgentMessageCheckpoint>,
        AgentMessageCheckpoint,
        Option<AgentConversationMutation>,
        Authority,
    ) -> Fut,
    Fut: Future<Output = Result<AgentUpdateOutcome, SandboxStoreError>>,
{
    commit(current, previous, next, mutation, Authority::Live)
}

// formal: core — Select the coordination and expected readback for the typed checkpoint authority. | conversation_message_store::rules::commit_plan
pub fn plan(authority: &Authority, has_mutation: bool) -> rules::CommitPlan {
    let publication = match authority {
        Authority::Live => rules::Publication::Live,
        Authority::Capacity(_) => rules::Publication::Capacity,
        Authority::Reopen(_) | Authority::StaleTurn | Authority::TurnPolicy => {
            rules::Publication::Other
        }
    };
    rules::commit_plan(publication, has_mutation)
}
