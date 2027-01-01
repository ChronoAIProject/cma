use cma_core_store::operation_claims::{expiry_index, OPERATIONS};
use layer2_core::StoreError;
use mongodb::{bson::Document, Database};

use super::super as store;
use super::*;

impl MongoStores {
    pub(crate) async fn declare_schema(db: &Database) -> Result<(), StoreError> {
        MongoSandboxStore::prepare_schema(db).await?;
        MongoProfileStore::prepare_schema(db).await?;
        MongoSandboxCredentialStore::prepare_schema(db).await?;
        MongoTriggerDefinitionStore::prepare_schema(db).await?;
        MongoAuthStore::prepare_schema(db).await?;
        store::MongoSubscriptionStore::prepare_schema(db).await?;
        MongoUserDirectoryStore::prepare_schema(db).await?;
        MongoPlatformSettingsStore::prepare_schema(db).await?;
        MongoAdmissionControlStore::prepare_schema(db).await?;
        store::MongoRegistrationCapacityStore::prepare_schema(db).await?;
        store::MongoAdmissionCeilingsStore::prepare_schema(db).await?;
        prepare_operation_ledger(db).await?;
        store::MongoAgentLifecycleStore::prepare_schema(db).await?;
        store::agent_ownership::MongoAgentOwnership::prepare_schema(db)
            .await
            .map_err(|error| StoreError::Unavailable(error.to_string()))?;
        store::bot_setups::MongoBotSetupStore::prepare_schema(db).await?;
        store::bots::MongoBotStore::prepare_schema(db)
            .await
            .map_err(|_| StoreError::Unavailable("initialize bot store".into()))?;
        store::bot_setup_contexts::MongoBotSetupContextStore::prepare_schema(db).await?;
        store::event_workers::MongoEventWorkerProfileStore::prepare_schema(db)
            .await
            .map_err(|_| StoreError::Unavailable("initialize event worker profiles".into()))?;
        store::legacy_schema::declare_native_warm_pool_targets(db).await?;
        prepare_message_feedback(db).await?;
        store::sandbox_color_schema::prepare_schema(db).await?;
        store::request_limits::MongoRequestLimits::prepare_schema(db).await?;
        store::runtime_routing::MongoRuntimeRouting::prepare_schema(db).await?;
        store::creation_outcomes::CreationOutcomes::prepare_schema(db).await?;
        store::schema::ensure_collections(
            db,
            &[
                crate::document_artifacts::COLLECTION,
                crate::document_artifacts::QUOTA_COLLECTION,
            ],
        )
        .await?;
        let documents = crate::document_artifacts::document_store(db.clone());
        documents
            .ensure_indexes()
            .await
            .map_err(|_| StoreError::Unavailable("initialize document registry".into()))?;
        documents.prepare_reclamation_indexes().await.map_err(|_| {
            StoreError::Unavailable("initialize document reclamation indexes".into())
        })?;
        Ok(())
    }
}

/// Create the operation ledger and the index that expires its outcomes.
async fn prepare_operation_ledger(db: &Database) -> Result<(), StoreError> {
    store::schema::ensure_collections(db, &[OPERATIONS]).await?;
    let operations: mongodb::Collection<Document> =
        store::durability::majority_collection(db, OPERATIONS);
    store::schema::startup_indexes(&operations, [expiry_index()])
        .await
        .map_err(|error| StoreError::Unavailable(format!("operation outcome index: {error}")))
}

#[cfg(test)]
pub(crate) async fn open_operation_ledger(
    client: &Client,
    database: &str,
) -> Result<CoreStore, StoreError> {
    let database = client.database(database);
    prepare_operation_ledger(&database).await?;
    Ok(CoreStore::new(database))
}

pub(in crate::store) async fn prepare_message_feedback(db: &Database) -> Result<(), StoreError> {
    use cma_core_store::message_feedback::{index, COLLECTION};

    store::schema::ensure_collections(db, &[COLLECTION]).await?;
    let rows = store::durability::majority_collection::<Document>(db, COLLECTION);
    store::schema::startup_indexes(&rows, [index()])
        .await
        .map_err(|_| StoreError::Unavailable("initialize message feedback index".into()))
}
