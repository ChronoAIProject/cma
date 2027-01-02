use crate::external_event_read_policy::retained_event_record;
use layer2_core::{
    resource_access::{CallerContext, ResourceTarget},
    sandbox::agent_io::{
        AgentCommand, AgentCommandService, CommandLedgerError, CommandSubmission,
        CommandSubmissionSource, QueuedCancellationError, QueuedCancellationOutcome,
        QueuedCancellationReservation, QueuedCancellationStatusView, QueuedCancellationSubmission,
        QueuedCancellationWriteEffects,
    },
};

pub struct QueuedCancellationWriter<'a>(QueuedCancellationWriteEffects<'a>);

impl<'a> QueuedCancellationWriter<'a> {
    // formal: no decision — Borrow the existing command writer.
    pub fn new(commands: &'a AgentCommandService) -> Self {
        Self(commands.queued_cancellation_write_effects())
    }

    // formal: core — Fence the Store result and replay its exact committed payload when present. | crate::external_event_read_policy::retained_event_record
    pub async fn cancel_queued_response(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: QueuedCancellationSubmission,
    ) -> Result<QueuedCancellationStatusView, QueuedCancellationError> {
        submission.target.fingerprint(&submission.agent_id)?;
        let (authorized, command) = self.0
            .prepare(
                context,
                credential,
                source,
                CommandSubmission {
                    agent_id: submission.agent_id,
                    command: AgentCommand::Interrupt,
                    idempotency_key: submission.idempotency_key,
                    expected_agent_revision: None,
                    requested_model: None,
                },
            )
            .await?;
        let agent = authorized
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let resource = ResourceTarget::Agent {
            agent_id: agent.id.clone(),
        };
        let request = QueuedCancellationReservation {
            command,
            target: submission.target,
            observed_agent: agent.clone().into(),
        };
        request.validate()?;
        let result = self.0.cancel(&authorized, agent, request.clone()).await;
        self.0.fence(&authorized, &resource).await?;
        let applied = match result?? {
            QueuedCancellationOutcome::NotAdmitted => None,
            QueuedCancellationOutcome::Applied(value) => Some(value),
        };
        let value = retained_event_record(applied).map_err(|()| QueuedCancellationError::NotAdmitted)?;
        Ok(request.replay(value.record, Some(value.binding), value.response)?.into())
    }
}
