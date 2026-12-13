use crate::resource_access::{CallerContext, ResourceCapability, ResourceTarget};

use super::super::{
    AgentCommand, AgentCommandService, CommandAdmissionError, CommandLedgerError,
    CommandSubmission, CommandSubmissionSource,
};
use super::{
    QueuedCancellationOutcome, QueuedCancellationReservation, QueuedCancellationStatusView,
    QueuedCancellationSubmission,
};

#[derive(Debug, thiserror::Error)]
pub enum QueuedCancellationError {
    #[error(transparent)]
    Admission(#[from] CommandAdmissionError),
    #[error("the original queued cancellation was not admitted and its source revision is permanently stale")]
    NotAdmitted,
    #[error("the queued Trigger cancellation requires the current Agent owner")]
    OwnerRequired,
}

impl From<CommandLedgerError> for QueuedCancellationError {
    fn from(error: CommandLedgerError) -> Self {
        Self::Admission(error.into())
    }
}

impl AgentCommandService {
    pub async fn cancel_queued_response(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: QueuedCancellationSubmission,
    ) -> Result<QueuedCancellationStatusView, QueuedCancellationError> {
        submission.target.fingerprint(&submission.agent_id)?;
        let (authorized, command) = self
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
        let capability = ResourceCapability::OperateAgent;
        let result = self
            .with_authority_bound(
                &authorized,
                capability,
                self.cancel_with_projection_owner(agent, request.clone()),
            )
            .await;
        let validated = || -> Result<_, QueuedCancellationError> {
            match result?? {
                QueuedCancellationOutcome::NotAdmitted => Err(QueuedCancellationError::NotAdmitted),
                QueuedCancellationOutcome::Applied(value) => {
                    Ok(request.replay(value.record, Some(value.binding), value.response)?)
                }
            }
        };
        let result = validated();
        if let Ok(value) = &result {
            self.confirm_fresh_receipt(
                &request.command.envelope.command_id,
                &value.record,
                request.command.authority_deadline,
            );
        }
        self.fence(&authorized, &resource, capability).await?;
        Ok(result?.into())
    }
}
