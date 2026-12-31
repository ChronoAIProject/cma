use cma_connections::{
    ConnectionError, ConnectionProfileFacts, ConnectionProfileLookup, ConnectionServiceProfile,
};
use layer2_core::{profiles::SandboxProfileStore, SandboxProfileId};

use super::profile_services::connection_service_profile;
use crate::store::MongoProfileStore;

#[async_trait::async_trait]
impl ConnectionProfileLookup for MongoProfileStore {
    // formal: blocked — The async Mongo SandboxProfileStore yields the original profile and store error. Connections connection_target_record_visible checks the projected owner, visibility and retirement facts. | profile_target_checks_create_capability_current_visibility_and_retirement
    async fn profile(
        &self,
        id: &SandboxProfileId,
    ) -> Result<Option<ConnectionProfileFacts>, ConnectionError> {
        self.sandbox_profile(id)
            .await
            .map_err(|_| ConnectionError::Unavailable)
            .map(|profile| {
                profile.map(|profile| ConnectionProfileFacts {
                    id: profile.id,
                    owner: profile.owner,
                    visibility: profile.visibility,
                    retired: profile.retired_at.is_some(),
                })
            })
    }

    // formal: blocked — The async Mongo SandboxProfileStore returns the requested revision or its store error. Connections connection_target_record_visible gates the revision read. | profile_target_pins_the_exact_revision_and_reads_policy_only_after_selection
    async fn revision(
        &self,
        id: &SandboxProfileId,
        revision: u32,
    ) -> Result<Option<Box<dyn ConnectionServiceProfile>>, ConnectionError> {
        self.sandbox_profile_revision(id, revision)
            .await
            .map_err(|_| ConnectionError::Unavailable)
            .map(|revision| revision.map(|revision| connection_service_profile(revision.content)))
    }
}
