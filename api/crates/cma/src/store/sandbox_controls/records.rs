use mongodb::{bson::Document, Collection};

pub(super) use cma_core_store::sandbox_control_storage::records::document;
pub(in crate::store) use cma_core_store::sandbox_control_storage::records::read;

pub(in crate::store) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    let indexes = cma_core_store::sandbox_control_storage::records::indexes();
    crate::store::schema::startup_indexes(collection, indexes)
        .await
        .map(|_| ())
        .map_err(|_| layer2_core::StoreError::Unavailable("create Sandbox control indexes".into()))
}
