//! Existing command Store and authority effects for the external-event read.

use super::{
    admission_service::bounded, AdmittedAgentCommand, AgentCommandService, CommandAdmissionError,
};
use crate::resource_access::{
    AccessPurpose, AuthorizedResource, CallerContext, ResourceCapability, ResourceTarget,
};

pub struct ExternalEventReadEffects<'a>(&'a AgentCommandService);

impl AgentCommandService {
    // formal: no decision — Borrow the existing Store and authority effects.
    pub fn external_event_read_effects(&self) -> ExternalEventReadEffects<'_> {
        ExternalEventReadEffects(self)
    }
}

impl ExternalEventReadEffects<'_> {
    // formal: no decision — Retain the original unbounded Store observation.
    pub async fn get_external_event_command(
        &self,
        key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandAdmissionError> {
        Ok(self.0.store.get_external_event_command(key).await?)
    }

    // formal: no decision — Authorize the original caller for the timed ViewHistory read.
    pub async fn authorize(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
    ) -> Result<AuthorizedResource, CommandAdmissionError> {
        Ok(bounded(self.0.access.authorize(
            context, credential, target, ResourceCapability::ViewHistory, AccessPurpose::Read,
        ))
        .await??)
    }

    // formal: no decision — Keep the original read and its result within the captured authority bound.
    pub async fn get_command_under_authority(
        &self,
        authorized: &AuthorizedResource,
        key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandAdmissionError> {
        Ok(self.0.with_authority_bound(
            authorized,
            ResourceCapability::ViewHistory,
            self.0.store.get_external_event_command(key),
        )
        .await??)
    }

    // formal: no decision — Use the original read fence for the same ViewHistory result.
    pub async fn fence(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
    ) -> Result<(), CommandAdmissionError> {
        self.0.fence(authorized, target, ResourceCapability::ViewHistory).await
    }
}
