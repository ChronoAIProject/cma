use cma_connections::{
    ConnectionError, ConnectionProfileFacts, ConnectionProfileLookup, ConnectionServiceProfile,
};
use layer2_core::{
    profiles::{ProfileVisibility, SandboxProfileStore},
    SandboxProfileId,
};

use super::profile_services::connection_service_profile;
use crate::store::MongoProfileStore;

#[async_trait::async_trait]
impl ConnectionProfileLookup for MongoProfileStore {
    // formal: blocked — Async Mongo SandboxProfileStore supplies the owner and publication state for the verified visibility rule.
    async fn profile(
        &self,
        id: &SandboxProfileId,
    ) -> Result<Option<ConnectionProfileFacts>, ConnectionError> {
        Ok(self
            .sandbox_profile(id)
            .await
            .map_err(|_| ConnectionError::Unavailable)?
            .map(|profile| ConnectionProfileFacts {
                id: profile.id,
                owner: profile.owner,
                public: profile.visibility == ProfileVisibility::Public,
                retired: profile.retired_at.is_some(),
            }))
    }

    // formal: blocked — Async Mongo SandboxProfileStore loads the exact requested revision after the checked target visibility decision.
    async fn revision(
        &self,
        id: &SandboxProfileId,
        revision: u32,
    ) -> Result<Option<Box<dyn ConnectionServiceProfile>>, ConnectionError> {
        Ok(self
            .sandbox_profile_revision(id, revision)
            .await
            .map_err(|_| ConnectionError::Unavailable)?
            .map(|revision| connection_service_profile(revision.content)))
    }
}
