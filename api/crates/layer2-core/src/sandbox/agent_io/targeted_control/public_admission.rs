use crate::resource_access::{
    AuthorizedResource, CallerContext, ResourceCapability, ResourceTarget,
};
use crate::sandbox::Agent;

use super::super::admission_service::command_capability;
use super::super::{
    AgentCommand, AgentCommandService, CommandAdmissionError, CommandLedgerError,
    CommandSubmissionSource,
};
use super::{
    AdmittedTargetedControl, ResponseControlRuntimeSupport, TargetedControlInspection,
    TargetedControlReservation, TargetedControlStatusView, TargetedControlSubmission,
};

/// Additive interface error; v1 admission errors and persisted failures retain
/// their existing meanings. A later capability race remains a generic conflict.
#[derive(Debug, thiserror::Error)]
pub enum TargetedControlError {
    #[error(transparent)]
    Admission(#[from] CommandAdmissionError),
    #[error("the observed runtime does not support this control operation")]
    CapabilityUnsupported,
    #[error("the original response control intent was not admitted and is permanently stale")]
    NotAdmitted,
}

impl From<CommandLedgerError> for TargetedControlError {
    fn from(error: CommandLedgerError) -> Self {
        Self::Admission(error.into())
    }
}

impl AgentCommandService {
    /// Exact receipt recovery precedes target/capability checks. All reads and
    /// writes retain the same fresh operation authorization and bounded fence.
    pub async fn admit_response_control(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: TargetedControlSubmission,
    ) -> Result<TargetedControlStatusView, TargetedControlError> {
        let (authorized, mut request) = self
            .prepare_targeted(context, credential, source, submission)
            .await?;
        // Both store phases share one retry scheduling budget. Active database
        // attempts and ambiguous commits must still finish normally; this is
        // separate from the original credential authority deadline.
        request.revision_policy = super::ControlRevisionPolicy::PublicCancel;
        request.retry_deadline =
            Some(tokio::time::Instant::now() + std::time::Duration::from_secs(5));
        let resource = ResourceTarget::Agent {
            agent_id: request.command.envelope.agent_id.clone(),
        };
        let capability = command_capability(&request.command.envelope.command);
        let result = self
            .with_authority_bound(&authorized, capability, async {
                let agent = authorized
                    .snapshot
                    .lineage
                    .agent
                    .as_ref()
                    .ok_or(CommandLedgerError::Corrupt)?;
                match self.reserve_response_control(&request, agent).await {
                    Ok(result) => Ok::<_, TargetedControlError>(result),
                    Err(error) => {
                        let agent = self
                            .refresh_interrupt_observation(
                                &authorized,
                                &resource,
                                &mut request,
                                error,
                            )
                            .await?;
                        self.reserve_response_control(&request, &agent).await
                    }
                }
            })
            .await;
        let validated = || -> Result<_, TargetedControlError> {
            let result = result??;
            Ok(request.replay(result.record, Some(result.binding))?)
        };
        let result = validated();
        if let Ok(control) = &result {
            self.confirm_fresh_receipt(
                &request.command.envelope.command_id,
                &control.record,
                request.command.authority_deadline,
            );
        }
        self.fence(&authorized, &resource, capability).await?;
        let result = result?;
        self.notify_new_cancel(&request.command.envelope, &result.record)
            .await;
        Ok(TargetedControlStatusView::from_record(&result))
    }

    async fn reserve_response_control(
        &self,
        request: &TargetedControlReservation,
        agent: &Agent,
    ) -> Result<AdmittedTargetedControl, TargetedControlError> {
        if let Some(existing) = self.inspect_response_control(request, agent).await? {
            return Ok(*existing);
        }
        self.require_model_credit(&request.command.envelope.command)
            .map_err(CommandAdmissionError::from)?;
        Ok(self
            .store
            .reserve_targeted_control(request.clone())
            .await
            .map_err(|error| trace_rejection(request, "reserve", error))?)
    }

    /// Output can advance between authorization and commit. Reinspect the same
    /// key once under the original authority, submitted revision and target.
    pub(in crate::sandbox::agent_io) async fn refresh_interrupt_observation(
        &self,
        authorized: &AuthorizedResource,
        resource: &ResourceTarget,
        request: &mut TargetedControlReservation,
        error: TargetedControlError,
    ) -> Result<Agent, TargetedControlError> {
        if !matches!(
            error,
            TargetedControlError::Admission(CommandAdmissionError::Ledger(
                CommandLedgerError::Conflict
            ))
        ) || !matches!(request.command.envelope.command, AgentCommand::Interrupt)
        {
            return Err(error);
        }
        let Some(deadline) = request.retry_deadline else {
            return Err(error);
        };
        if tokio::time::Instant::now() >= deadline {
            return Err(error);
        }
        let current = self
            .access
            .current_read_snapshot(authorized, resource, ResourceCapability::OperateAgent)
            .await
            .map_err(CommandAdmissionError::from)?;
        let agent = current.lineage.agent.ok_or(CommandLedgerError::Corrupt)?;
        if agent.revision <= request.command.expected_agent_revision
            || agent.revision <= request.observed_agent_revision
            || tokio::time::Instant::now() >= deadline
        {
            return Err(error);
        }
        request.observed_agent_revision = agent.revision;
        request.validate_current(&agent, &current.lineage.sandbox)?;
        Ok(agent)
    }

    pub(in crate::sandbox::agent_io) async fn inspect_response_control(
        &self,
        request: &TargetedControlReservation,
        agent: &Agent,
    ) -> Result<Option<Box<AdmittedTargetedControl>>, TargetedControlError> {
        if agent.revision != request.observed_agent_revision {
            return Err(CommandLedgerError::Conflict.into());
        }
        let command = &request.command.envelope.command;
        let supported =
            ResponseControlRuntimeSupport::from_runtime(&agent.capabilities).supports(command);
        // Reservation checks the original key before validating the exact source,
        // current policy and turn in one transaction. An exact supported interrupt
        // needs no preliminary resource writes or separate response read.
        if matches!(command, AgentCommand::Interrupt)
            && supported
            && agent.revision == request.command.expected_agent_revision
            && agent.conversation.active_turn == Some(request.target.turn_sequence)
        {
            return Ok(None);
        }
        let output_advanced = match self
            .store
            .inspect_targeted_control(request.clone())
            .await
            .map_err(|error| trace_rejection(request, "inspect", error))?
        {
            TargetedControlInspection::Existing(existing) => return Ok(Some(existing)),
            TargetedControlInspection::NotAdmitted => {
                return Err(TargetedControlError::NotAdmitted)
            }
            TargetedControlInspection::Missing => false,
            TargetedControlInspection::MissingAfterOutputAdvance => true,
        };
        let response = self
            .store
            .get_response_command(&request.target.response_id)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        request
            .validate_target_with_output_advance(agent, &response, output_advanced)
            .map_err(|error| trace_rejection(request, "observed_target", error))?;
        if !supported {
            return Err(TargetedControlError::CapabilityUnsupported);
        }
        Ok(None)
    }
}

fn trace_rejection(
    request: &TargetedControlReservation,
    stage: &'static str,
    error: CommandLedgerError,
) -> CommandLedgerError {
    tracing::warn!(
        agent_id = %request.command.envelope.agent_id,
        response_id = %request.target.response_id,
        expected_agent_revision = request.command.expected_agent_revision,
        observed_agent_revision = request.observed_agent_revision,
        stage,
        code = error.code(),
        "response control public admission refused"
    );
    error
}
