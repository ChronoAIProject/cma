use mongodb::{bson::Document, Collection};

pub(in crate::store) use cma_am_agent_commands::records::{document, read};

pub(in crate::store) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    cma_am_agent_commands::records::ensure_indexes(
        collection,
        super::command_review::startup_index(),
    )
    .await
}
