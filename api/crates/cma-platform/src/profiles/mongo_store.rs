//! MongoDB collections and initialization for profile drafts and revisions.

use cma_kit_mongo::majority_collection;
use mongodb::{bson::Document, Client, Collection, Database, IndexModel};
use std::sync::{Arc, RwLock};

use crate::StoreError;

use super::index_plan::{
    profile_collection_indexes, AGENT_PROFILES, AGENT_PROFILE_REVISIONS, SANDBOX_PROFILES,
    SANDBOX_PROFILE_REVISIONS, WORKSPACE_PROFILES, WORKSPACE_PROFILE_REVISIONS,
};

/// Profile drafts and revisions can share the caller's runtime Mongo client.
#[derive(Clone)]
pub struct MongoProfileCollections {
    pub client: Client,
    pub held_default_profiles: Arc<RwLock<Vec<String>>>,
    pub agent_profiles: Collection<Document>,
    pub agent_revisions: Collection<Document>,
    pub workspace_profiles: Collection<Document>,
    pub workspace_revisions: Collection<Document>,
    pub sandbox_profiles: Collection<Document>,
    pub sandbox_revisions: Collection<Document>,
}

impl MongoProfileCollections {
    // formal: no decision — Bind the six fixed majority collection handles and a shared empty hold set.
    pub fn handles(database: &Database) -> Self {
        Self {
            client: database.client().clone(),
            held_default_profiles: Default::default(),
            agent_profiles: majority_collection(database, AGENT_PROFILES),
            agent_revisions: majority_collection(database, AGENT_PROFILE_REVISIONS),
            workspace_profiles: majority_collection(database, WORKSPACE_PROFILES),
            workspace_revisions: majority_collection(database, WORKSPACE_PROFILE_REVISIONS),
            sandbox_profiles: majority_collection(database, SANDBOX_PROFILES),
            sandbox_revisions: majority_collection(database, SANDBOX_PROFILE_REVISIONS),
        }
    }
}

/// Startup supplies either the existing recording mode or direct MongoDB access.
#[async_trait::async_trait]
pub trait ProfileSchemaPort: Send {
    async fn ensure_collections(
        &mut self,
        database: &Database,
        names: &[&str],
    ) -> Result<(), StoreError>;

    async fn startup_indexes(
        &mut self,
        collection: &Collection<Document>,
        indexes: Vec<IndexModel>,
    ) -> mongodb::error::Result<()>;
}

// formal: blocked — The async startup port supplies the MongoDB collection and index effects. | profiles::index_plan::profile_index_targets
pub async fn prepare_schema(
    database: &Database,
    port: &mut impl ProfileSchemaPort,
) -> Result<(), StoreError> {
    let batches = profile_collection_indexes();
    let names = batches.each_ref().map(|(name, _)| *name);
    port.ensure_collections(database, &names).await?;
    for (name, indexes) in batches {
        let collection = majority_collection::<Document>(database, name);
        port.startup_indexes(&collection, indexes)
            .await
            .map_err(|error| {
                StoreError::Unavailable(format!(
                    "profile indexes on {}: {error}",
                    collection.name()
                ))
            })?;
    }
    Ok(())
}
