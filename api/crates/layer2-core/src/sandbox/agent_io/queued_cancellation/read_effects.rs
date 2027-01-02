//! Current resource and Store effects for the Service queued cancellation reader.
use crate::{
    ids::AgentResponseId,
    resource_access::{AccessPurpose, AuthorizedResource, CallerContext, ResourceCapability, ResourceOwner, ResourceTarget},
    sandbox::Agent,
};

use super::super::{
    AdmittedAgentCommand, AgentCommandService, CommandAdmissionError, CommandLedgerError,
    admission_service::bounded,
};

pub struct QueuedCancellationReadEffects<'a>(&'a AgentCommandService);

impl AgentCommandService {
    // formal: no decision — Borrow the current authorization and Store for the queued cancellation read.
    pub fn queued_cancellation_read_effects(&self) -> QueuedCancellationReadEffects<'_> {
        QueuedCancellationReadEffects(self)
    }
}

impl QueuedCancellationReadEffects<'_> {
    // formal: no decision — Authorize the original Agent under OperateAgent in read mode.
    pub async fn authorize(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
    ) -> Result<AuthorizedResource, CommandAdmissionError> {
        Ok(bounded(self.0.access.authorize(
            context,
            credential,
            target,
            ResourceCapability::OperateAgent,
            AccessPurpose::Read,
        ))
        .await??)
    }

    // formal: no decision — Return the original nested Store result under the existing authority bound.
    pub async fn response(
        &self,
        authorized: &AuthorizedResource,
        response_id: &AgentResponseId,
    ) -> Result<Result<Option<AdmittedAgentCommand>, CommandLedgerError>, CommandAdmissionError> {
        self.0.with_authority_bound(
            authorized,
            ResourceCapability::OperateAgent,
            self.0.store.get_response_command(response_id),
        )
        .await
    }

    // formal: no decision — Keep the original final operation authority fence.
    pub async fn fence(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
    ) -> Result<(), CommandAdmissionError> {
        self.0.fence(authorized, target, ResourceCapability::OperateAgent).await
    }

    // formal: no decision — Use the same stored response comparison shared with the reservation.
    pub fn validate_source(
        &self,
        agent: &Agent,
        owner: &ResourceOwner,
        response: &AdmittedAgentCommand,
        response_id: &AgentResponseId,
    ) -> Result<(), CommandLedgerError> {
        super::reservation::validate_source(agent, owner, response, response_id)
    }
}
