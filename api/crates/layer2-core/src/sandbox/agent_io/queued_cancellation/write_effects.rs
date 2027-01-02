//! Current command admission and Store effects for queued cancellation.
use crate::{
    resource_access::{AuthorizedResource, CallerContext, ResourceCapability, ResourceTarget},
    sandbox::Agent,
};

use super::{
    QueuedCancellationError, QueuedCancellationOutcome, QueuedCancellationReservation,
};
use super::super::{
    AgentCommandService, CommandAdmissionError, CommandReservation, CommandSubmission,
    CommandSubmissionSource,
};

pub struct QueuedCancellationWriteEffects<'a>(&'a AgentCommandService);

impl AgentCommandService {
    // formal: no decision — Borrow the original command admission, owner and Store.
    pub fn queued_cancellation_write_effects(&self) -> QueuedCancellationWriteEffects<'_> {
        QueuedCancellationWriteEffects(self)
    }
}

impl QueuedCancellationWriteEffects<'_> {
    // formal: no decision — Forward the same cancellation command to the installed admission service.
    pub async fn prepare(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
    ) -> Result<(AuthorizedResource, CommandReservation), CommandAdmissionError> {
        self.0.prepare(context, credential, source, submission).await
    }

    // formal: no decision — Apply the original ownership-aware write under the same operation bound.
    pub async fn cancel(
        &self,
        authorized: &AuthorizedResource,
        agent: &Agent,
        request: QueuedCancellationReservation,
    ) -> Result<Result<QueuedCancellationOutcome, QueuedCancellationError>, CommandAdmissionError> {
        self.0.with_authority_bound(
            authorized,
            ResourceCapability::OperateAgent,
            self.0.cancel_with_projection_owner(agent, request),
        )
        .await
    }

    // formal: no decision — Fence the saved result with the original operation authority.
    pub async fn fence(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
    ) -> Result<(), CommandAdmissionError> {
        self.0.fence(authorized, target, ResourceCapability::OperateAgent).await
    }
}
