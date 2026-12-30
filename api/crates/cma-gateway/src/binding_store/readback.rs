//! Read binding and conversation records through their retained MongoDB indexes.
use super::{binding_driver_error, require_unique_index};
use crate::{binding_documents::integer, rules::binding_fence_rules::binding_page_limit};
use layer2_core::{
    sandbox::{binding::store::conversation_storage_key_for, store::SandboxStoreError},
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    Collection, Cursor,
};

// Proof open — Bind the supplied record ID to the exact MongoDB primary-key read.
pub async fn binding_by_id(
    records: &Collection<Document>,
    id: &str,
) -> Result<Option<Document>, SandboxStoreError> {
    records
        .find_one(doc! {"_id": id})
        .await
        .map_err(binding_driver_error)
}

// Proof open — Bind the supplied identity and generation to the composite conversation key.
pub async fn conversation_by_id(
    conversations: &Collection<Document>,
    binding: &str,
    generation: u64,
    id: &str,
) -> Result<Option<Document>, SandboxStoreError> {
    let key = conversation_storage_key_for(binding, generation, id);
    conversations
        .find_one(doc! {"_id": key})
        .await
        .map_err(binding_driver_error)
}

// Proof open — Bind index verification and BSON generation conversion ahead of the scoped Agent lookup.
pub async fn conversation_for_agent(
    conversations: &Collection<Document>,
    associations_verified: bool,
    binding: &str,
    generation: u64,
    agent: &AgentId,
) -> Result<Option<Document>, SandboxStoreError> {
    require_unique_index(associations_verified)?;
    conversations
        .find_one(doc! {
            "binding_id": binding,
            "generation": integer(generation)?,
            "record.agent_id": agent.as_str(),
        })
        .await
        .map_err(binding_driver_error)
}

// Proof open — Bind the MongoDB query, exclusive cursor and order to the exact page inputs.
pub async fn conversation_page(
    conversations: &Collection<Document>,
    binding: &str,
    generation: u64,
    after: Option<&str>,
    limit: u16,
) -> Result<Cursor<Document>, SandboxStoreError> {
    let limit = binding_page_limit(limit).map_err(SandboxStoreError::InvalidTransaction)?;
    let mut query = doc! {"binding_id":binding, "generation":integer(generation)?};
    if let Some(after) = after {
        query.insert("conversation_id", doc! {"$gt":after});
    }
    conversations
        .find(query)
        .sort(doc! {"conversation_id":1})
        .limit(limit)
        .await
        .map_err(binding_driver_error)
}
