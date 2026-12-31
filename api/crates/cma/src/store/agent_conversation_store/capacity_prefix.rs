use cma_core_store::conversation_capacity_prefix::{self, PrefixPersistenceError};
use layer2_core::sandbox::store::AgentConversationCapacitySettlement;
use mongodb::{bson::Document, ClientSession};

use super::{ApplyError, MongoSandboxStore};

pub(super) use conversation_capacity_prefix::matches;

pub(in crate::store) async fn preserve(
    store: &MongoSandboxStore,
    row: &Document,
    proof: &AgentConversationCapacitySettlement,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .preserve_conversation_capacity_prefix(row, proof, session)
        .await
        .map_err(|error| match error {
            PrefixPersistenceError::Domain(error) => ApplyError::Domain(error),
            PrefixPersistenceError::Driver(error) => ApplyError::Driver(error),
        })
}
