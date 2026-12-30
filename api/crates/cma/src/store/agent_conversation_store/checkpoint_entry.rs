use super::{checkpoint::read, *};
use layer2_core::sandbox::store::AgentMessageCheckpoint;

pub(super) async fn load(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
    Ok(load_snapshot(store, id)
        .await?
        .and_then(|snapshot| snapshot.checkpoint))
}

pub(super) async fn load_snapshot(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<Option<layer2_core::sandbox::store::AgentMessageSnapshot>, SandboxStoreError> {
    store
        .agents
        .find_one(doc! { "_id": id.as_str() })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(|row| {
            Ok(layer2_core::sandbox::store::AgentMessageSnapshot {
                agent: read_agent(row)?,
                checkpoint: read(row)?,
            })
        })
        .transpose()
}

pub(in crate::store) enum Authority {
    Live,
    StaleTurn,
    TurnPolicy,
    Reopen(Box<layer2_core::sandbox::store::AgentReopenGuard>),
    Capacity(Box<layer2_core::sandbox::store::AgentConversationCapacitySettlement>),
}
