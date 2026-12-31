use std::sync::Arc;

use cma_connections::{
    ConnectionError, ConnectionLaunchFacts, ConnectionLaunchLookup, ConnectionServiceProfile,
};
use layer2_core::{
    trigger_domain::{LaunchStore, TriggerId, TriggerProfileReader, TriggerStore},
    LaunchId, SubjectId,
};

use super::profile_services::connection_service_profile;
use crate::store::{MongoProfileStore, MongoTriggerDefinitionStore};

pub(super) struct LaunchTargets {
    pub(super) triggers: Arc<MongoTriggerDefinitionStore>,
    pub(super) profiles: Arc<MongoProfileStore>,
}

#[async_trait::async_trait]
impl ConnectionLaunchLookup for LaunchTargets {
    // formal: blocked — Async Mongo LaunchStore supplies the exact owner-bound row for the verified launch grant source.
    async fn launch(
        &self,
        id: &LaunchId,
        owner: &SubjectId,
    ) -> Result<Option<ConnectionLaunchFacts>, ConnectionError> {
        self.triggers
            .launch(id, owner)
            .await
            .map_err(|_| ConnectionError::Unavailable)
            .map(|launch| {
                launch.map(|launch| ConnectionLaunchFacts {
                    sandbox: launch.resolution.sandbox.id().cloned(),
                    trigger: launch.trigger_id,
                    revision: launch.revision_digest,
                })
            })
    }

    // formal: blocked — Async Mongo TriggerStore and TriggerProfileReader resolve the exact revision selected by the verified launch grant source.
    async fn revision_profile(
        &self,
        trigger: &TriggerId,
        revision: &str,
    ) -> Result<Option<Box<dyn ConnectionServiceProfile>>, ConnectionError> {
        let Some(revision) = self
            .triggers
            .trigger_revision(trigger, revision)
            .await
            .map_err(|_| ConnectionError::Unavailable)?
        else {
            return Ok(None);
        };
        self.profiles
            .read_trigger_profiles(&revision.content.target)
            .await
            .map(|profiles| Some(connection_service_profile(profiles.sandbox.content)))
            .map_err(|_| ConnectionError::Unavailable)
    }
}
