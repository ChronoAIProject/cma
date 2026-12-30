use layer2_core::StoreError;
use mongodb::Database;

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
        MongoOperationStore::prepare_schema(db).await?;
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
        store::message_feedback::MongoMessageFeedbackStore::prepare_schema(db).await?;
        store::sandbox_colors::MongoSandboxColorStore::prepare_schema(db).await?;
        store::request_limits::MongoRequestLimits::prepare_schema(db).await?;
        store::runtime_routing::MongoRuntimeRouting::prepare_schema(db).await?;
        store::creation_outcomes::CreationOutcomes::prepare_schema(db).await?;
        store::schema::ensure_collections(
            db,
            &[
                crate::composition::document_persistence::COLLECTION,
                crate::composition::document_persistence::QUOTA_COLLECTION,
            ],
        )
        .await?;
        let documents = crate::composition::document_persistence::document_store(db.clone());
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
