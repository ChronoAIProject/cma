use crate::{
    external_event_read_policy::retained_event_record,
    queued_cancellation_read_rules::queued_cancellation_caller,
};
use layer2_core::{
    AgentId,
    ids::AgentResponseId,
    resource_access::{CallerContext, ResourceAccessError, ResourceTarget},
    sandbox::agent_io::{
        AgentCommandService, CommandAdmissionError, CommandLedgerError, CommandStatusView,
        QueuedCancellationObservation, QueuedCancellationReadEffects, queued_cancellation_eligible,
    },
};

pub struct QueuedCancellationReader<'a>(QueuedCancellationReadEffects<'a>);

impl<'a> QueuedCancellationReader<'a> {
    // formal: no decision — Borrow the existing ResourceAccess and command Store.
    pub fn new(commands: &'a AgentCommandService) -> Self {
        Self(commands.queued_cancellation_read_effects())
    }

    /// Eligibility is observed under current human/API operation authority.
    /// It does not grant a later mutation or external Channel sender authority.
    // formal: core — Require a current ordinary principal, then fence the Store result before projecting cancellation status. | crate::queued_cancellation_read_rules::queued_cancellation_caller
    pub async fn observe_queued_cancellation(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        agent_id: &AgentId,
        response_id: &AgentResponseId,
    ) -> Result<QueuedCancellationObservation, CommandAdmissionError> {
        if !queued_cancellation_caller(context.validate_principal(), &context.actor) {
            return Err(CommandLedgerError::NotFound.into());
        }
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let authorized = self.0.authorize(context, credential, &target).await?;
        let result = self.0.response(&authorized, response_id).await;
        self.0.fence(&authorized, &target).await?;
        let response = retained_event_record(result??).map_err(|()| CommandLedgerError::NotFound)?;
        let agent = authorized
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let owner = authorized
            .snapshot
            .scope(&target)
            .map_err(ResourceAccessError::from)?
            .owner;
        self.0.validate_source(agent, &owner, &response, response_id)?;
        Ok(QueuedCancellationObservation {
            response: CommandStatusView::from_record(&response),
            command_revision: response.revision,
            cancellable: queued_cancellation_eligible(&response),
        })
    }
}
