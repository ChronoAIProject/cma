//! Bind retained writer floors to the application's credential collection and schema indexes.

use cma_core_store::work_schema::writer_floor;
use layer2_core::StoreError;
use mongodb::{bson::Document, ClientSession, Collection, Database};

use crate::store::{
    sandbox_mongo::MongoSandboxStore,
    schema::floor_indexes::{self, Index},
};

pub(in crate::store) use writer_floor::{retain_rows, COLLECTION};

pub(in crate::store) async fn verify(database: &Database) -> Result<(), StoreError> {
    writer_floor::verify(
        database,
        super::RENEWED_VERSION,
        super::RUNTIME_MIGRATION_VERSION,
        super::RUNTIME_IMAGE_ORIGIN_VERSION,
        super::MANAGED_MACHINE_ORIGIN_VERSION,
        |collection, filter| {
            Box::pin(floor_indexes::any(
                database,
                collection,
                filter,
                Index::Versions,
            ))
        },
    )
    .await
}

fn credentials(store: &MongoSandboxStore) -> Collection<Document> {
    store
        .client
        .database(&store.sandboxes.namespace().db)
        .collection(COLLECTION)
}

pub(in crate::store) async fn retain(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    writer_floor::retain_rows(&credentials(store), session).await
}

pub(in crate::store) async fn retain_runtime_migration(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    writer_floor::retain_runtime_migration(&credentials(store), session).await
}

pub(in crate::store) async fn retain_runtime_image_origin(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    writer_floor::retain_runtime_image_origin(&credentials(store), session).await
}

pub(in crate::store) async fn retain_managed_machine_origin(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
) -> Result<(), mongodb::error::Error> {
    writer_floor::retain_managed_machine_origin(&credentials(store), session).await
}
