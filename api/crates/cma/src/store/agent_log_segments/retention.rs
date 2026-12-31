//! Runtime retirement cannot erase segmented source or its ownership lineage.
use cma_core_store::agent_log_storage::retention_required;
use mongodb::ClientSession;

use super::{collections::collection, COLLECTIONS};
use crate::store::sandbox_mongo::MongoSandboxStore;

pub(in crate::store) async fn required(
    store: &MongoSandboxStore,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    retention_required(
        &store.agents,
        COLLECTIONS,
        super::writer_gate::COLLECTION,
        |name| collection(store, name),
        sandbox_id,
        session,
    )
    .await
}
