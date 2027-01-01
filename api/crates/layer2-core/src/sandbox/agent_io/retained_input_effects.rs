//! Existing command store and authority effects for retained binding input.
use super::{
    AdmittedAgentCommand, AgentCommandService, CommandAdmissionError, admission_service::bounded,
};
use crate::resource_access::{
    AccessPurpose, AuthorizedResource, CallerContext, ResourceCapability, ResourceTarget,
};
use std::time::SystemTime;

pub struct RetainedInputEffects<'a>(&'a AgentCommandService);

impl AgentCommandService {
    // formal: no decision — Borrow the existing command service.
    pub fn retained_input_effects(&self) -> RetainedInputEffects<'_> {
        RetainedInputEffects(self)
    }
}

impl RetainedInputEffects<'_> {
    // formal: no decision — Forward the original timed Interact authorization.
    pub async fn authorize(
        &self,
        context: &CallerContext,
        credential: &str,
        target: &ResourceTarget,
        started_at: SystemTime,
    ) -> Result<AuthorizedResource, CommandAdmissionError> {
        Ok(bounded(self.0.access.authorize(
            context,
            Some(credential),
            target,
            ResourceCapability::Interact,
            AccessPurpose::Mutation { started_at },
        ))
        .await??)
    }

    // formal: no decision — Forward the exact already qualified scope and key under the original time bound.
    pub async fn read(
        &self,
        authorized: &AuthorizedResource,
        scope: &str,
        key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandAdmissionError> {
        Ok(self.0.with_authority_bound(
            authorized,
            ResourceCapability::Interact,
            self.0.store.get_admitted_command(scope, key),
        )
        .await??)
    }

    // formal: no decision — Preserve the Interact revalidation after every read result.
    pub async fn fence(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
    ) -> Result<(), CommandAdmissionError> {
        self.0.fence(authorized, target, ResourceCapability::Interact).await
    }
}
