//! MongoDB collections and initialization for profile drafts and revisions.

use cma_platform::profiles::index_plan::profile_collection_indexes;
use layer2_core::StoreError;
use mongodb::{bson::Document, Client, Collection};

use super::{
    durability::majority_collection,
    sandbox_mongo::{
        AGENT_PROFILES, AGENT_PROFILE_REVISIONS, SANDBOX_PROFILES, SANDBOX_PROFILE_REVISIONS,
        WORKSPACE_PROFILES, WORKSPACE_PROFILE_REVISIONS,
    },
};

/// Profile drafts and revisions are separate from runtime aggregates, but use
/// the same Mongo client so publication can resolve references transactionally.
#[derive(Clone)]
pub struct MongoProfileStore {
    pub(super) client: Client,
    pub(super) lifecycle_claim: Option<ProfileLifecycleClaim>,
    pub(super) startup_document_containment: bool,
    pub(super) held_default_profiles: std::sync::Arc<std::sync::RwLock<Vec<String>>>,
    pub(super) agent_profiles: Collection<Document>,
    pub(super) agent_revisions: Collection<Document>,
    pub(super) workspace_profiles: Collection<Document>,
    pub(super) workspace_revisions: Collection<Document>,
    pub(super) sandbox_profiles: Collection<Document>,
    pub(super) sandbox_revisions: Collection<Document>,
}

impl MongoProfileStore {
    #[cfg(test)]
    pub(crate) async fn open(client: &Client, name: &str) -> Result<Self, StoreError> {
        let database = client.database(name);
        Self::prepare_schema(&database).await?;
        Ok(Self::handles(&database))
    }

    pub(super) async fn prepare_schema(database: &mongodb::Database) -> Result<(), StoreError> {
        let batches = profile_collection_indexes();
        let names = batches.each_ref().map(|(name, _)| *name);
        super::schema::ensure_collections(database, &names).await?;
        for (name, indexes) in batches {
            let collection = majority_collection::<Document>(database, name);
            super::schema::startup_indexes(&collection, indexes)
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

    pub(super) fn handles(database: &mongodb::Database) -> Self {
        Self {
            client: database.client().clone(),
            lifecycle_claim: None,
            startup_document_containment: false,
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

#[derive(Clone)]
pub(super) struct ProfileLifecycleClaim {
    owner: layer2_core::SubjectId,
    lease: super::LifecycleLease,
    writes: std::sync::Arc<tokio::sync::Mutex<()>>,
}

impl ProfileLifecycleClaim {
    pub(super) async fn seal(
        &self,
        database: &mongodb::Database,
        owner: Option<&str>,
        session: &mut mongodb::ClientSession,
    ) -> mongodb::error::Result<()> {
        if owner != Some(self.owner.as_str())
            || !super::agent_lifecycle_operations::seal_child_admission(
                database,
                self.owner.as_str(),
                &self.lease.id,
                &self.lease.token,
                session,
            )
            .await?
        {
            return Err(mongodb::error::Error::custom(
                "profile write lost its Agent lifecycle claim",
            ));
        }
        Ok(())
    }
}

impl MongoProfileStore {
    /// Bind the store used for this operation's immutable drafts and revisions.
    pub(crate) fn for_lifecycle(
        &self,
        owner: &layer2_core::SubjectId,
        lease: &super::LifecycleLease,
    ) -> Self {
        let mut scoped = self.clone();
        scoped.lifecycle_claim = Some(ProfileLifecycleClaim {
            owner: owner.clone(),
            lease: lease.clone(),
            writes: Default::default(),
        });
        scoped
    }

    pub(super) async fn serialize_lifecycle_profile_write(
        &self,
    ) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        match &self.lifecycle_claim {
            // Agent and Workspace preparation can run in parallel, but their
            // transactions both write the same lifecycle claim row.
            Some(claim) => Some(claim.writes.lock().await),
            None => None,
        }
    }

    pub(super) async fn seal_profile_lifecycle(
        &self,
        owner: Option<&str>,
        session: &mut mongodb::ClientSession,
    ) -> Result<(), super::profiles::PublishError> {
        if let Some(claim) = &self.lifecycle_claim {
            let database = self.client.database(&self.agent_profiles.namespace().db);
            claim
                .seal(&database, owner, session)
                .await
                .map_err(super::profiles::PublishError::Driver)?;
        }
        Ok(())
    }
}
