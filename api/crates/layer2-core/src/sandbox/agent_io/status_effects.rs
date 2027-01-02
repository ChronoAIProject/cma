//! Existing authority and Store effects for command status.
use super::{AdmittedAgentCommand, AgentCommandService, CommandAdmissionError, CommandLedgerError, admission_service::bounded};
use crate::{
    account_deletion::OpeningAccountStanding,
    ids::{AgentCommandId, AgentResponseId},
    resource_access::{AccessPurpose, AuthorizedResource, CallerContext, ResourceCapability, ResourceTarget},
};

pub struct CommandStatusEffects<'a>(&'a AgentCommandService);

impl AgentCommandService {
    // formal: no decision — Borrow the installed command service.
    pub fn command_status_effects(&self) -> CommandStatusEffects<'_> {
        CommandStatusEffects(self)
    }
}

impl CommandStatusEffects<'_> {
    // formal: no decision — Keep the original bounded command lookup.
    pub async fn command(&self, id: &AgentCommandId) -> Result<Option<AdmittedAgentCommand>, CommandAdmissionError> {
        Ok(bounded(self.0.store.get_command(id)).await??)
    }

    // formal: no decision — Keep the original bounded response lookup.
    pub async fn response(&self, id: &AgentResponseId) -> Result<Option<AdmittedAgentCommand>, CommandAdmissionError> {
        Ok(bounded(self.0.store.get_response_command(id)).await??)
    }

    // formal: no decision — Check the original caller and opening standing before reading the response.
    pub async fn authorize_caller(
        &self,
        context: &CallerContext,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<(), CommandAdmissionError> {
        Ok(bounded(self.0.access.authorize_read_caller(context, opening)).await??)
    }

    // formal: no decision — Forward the same bounded authorization for the stored Agent's ViewHistory.
    pub async fn authorize_record(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        opening: Option<&OpeningAccountStanding>,
    ) -> Result<AuthorizedResource, CommandAdmissionError> {
        Ok(bounded(self.0.access.authorize_for_purpose_with_opening_standing(
            context,
            credential,
            target,
            ResourceCapability::ViewHistory,
            AccessPurpose::Read,
            opening,
        ))
        .await??)
    }

    // formal: no decision — Retain the original reread result within the captured authority bound.
    pub async fn read_record(
        &self,
        authorized: &AuthorizedResource,
        id: &AgentCommandId,
    ) -> Result<Result<Option<(AdmittedAgentCommand, bool)>, CommandLedgerError>, CommandAdmissionError> {
        self.0.with_authority_bound(
            authorized,
            ResourceCapability::ViewHistory,
            self.0.store.get_command_for_read(id),
        )
        .await
    }

    // formal: no decision — Forward the original final ViewHistory fence.
    pub async fn fence(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
    ) -> Result<(), CommandAdmissionError> {
        self.0.fence(authorized, target, ResourceCapability::ViewHistory).await
    }
}
