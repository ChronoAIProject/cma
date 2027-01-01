use super::{
    control_rules::{
        control_inspection, newer_observation, observes_stop_again, Control, Inspection,
    },
    record::{control_end, left},
    *,
};
use layer2_core::sandbox::Agent;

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
    // formal: no decision — Carry the ledger error as an admission error.
    fn from(error: CommandLedgerError) -> Self {
        Self::Admission(error.into())
    }
}

impl AgentCommandService {
    /// Exact receipt recovery precedes target/capability checks. All reads and
    /// writes retain the same fresh operation authorization and bounded fence.
    // formal: no decision — Reserve the control, try once more after a fresh observation, and fence the answer before it is used.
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
        request.revision_policy = ControlRevisionPolicy::PublicCancel;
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
                match self.reserve_response_control(&request, agent, false).await {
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
                        self.reserve_response_control(&request, &agent, true).await
                    }
                }
            })
            .await;
        self.fence(&authorized, &resource, capability).await?;
        let result = result??;
        let result = request.replay(result.record, Some(result.binding))?;
        self.notify_new_cancel(&request.command.envelope, &result.record)
            .await;
        Ok(TargetedControlStatusView::from_record(&result))
    }

    // formal: no decision — Return the receipt that the inspection found, or reserve the control after the money check.
    async fn reserve_response_control(
        &self,
        request: &TargetedControlReservation,
        agent: &Agent,
        recovering: bool,
    ) -> Result<AdmittedTargetedControl, TargetedControlError> {
        if let Some(existing) = self
            .inspect_response_control(request, agent, recovering)
            .await?
        {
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
    // formal: core — Observe the Agent once more for a Stop that lost its observation. | ResourceAccessService | The first error is returned when the Stop may not look again or when nothing newer was seen. The target is validated on the new observation. Also decided by agent_command_service::control_rules::newer_observation. | agent_command_service::control_rules::observes_stop_again
    pub(super) async fn refresh_interrupt_observation(
        &self,
        authorized: &AuthorizedResource,
        resource: &ResourceTarget,
        request: &mut TargetedControlReservation,
        error: TargetedControlError,
    ) -> Result<Agent, TargetedControlError> {
        let Some(deadline) = request.retry_deadline else {
            return Err(error);
        };
        if !observes_stop_again(
            control_end(&error),
            work(&request.command.envelope.command),
            Some(left(deadline, tokio::time::Instant::now())),
        ) {
            return Err(error);
        }
        let current = self
            .access
            .current_read_snapshot(authorized, resource, ResourceCapability::OperateAgent)
            .await
            .map_err(CommandAdmissionError::from)?;
        let agent = current.lineage.agent.ok_or(CommandLedgerError::Corrupt)?;
        if !newer_observation(
            agent.revision,
            request.command.expected_agent_revision,
            request.observed_agent_revision,
            left(deadline, tokio::time::Instant::now()),
        ) {
            return Err(error);
        }
        request.observed_agent_revision = agent.revision;
        request.validate_current(&agent, &current.lineage.sandbox)?;
        Ok(agent)
    }

    // formal: core — Say what the store knows about this control before it is reserved. | AgentCommandStore | A receipt is returned before a missing support is reported. The target is checked against the stored response. Also decided by agent_command_service::control_rules::supported_control. | agent_command_service::control_rules::control_inspection
    pub(super) async fn inspect_response_control(
        &self,
        request: &TargetedControlReservation,
        agent: &Agent,
        recovering: bool,
    ) -> Result<Option<Box<AdmittedTargetedControl>>, TargetedControlError> {
        let command = &request.command.envelope.command;
        let supported =
            ResponseControlRuntimeSupport::from_runtime(&agent.capabilities).supports(command);
        // The transaction proves any same-turn output advance against the
        // original revision. A conflict still needs a fenced receipt or refusal.
        match control_inspection(
            Control {
                work: work(command),
                supported,
                recovering,
                expected_revision: request.command.expected_agent_revision,
                observed_revision: request.observed_agent_revision,
                target_turn: request.target.turn_sequence,
            },
            agent.revision,
            agent.conversation.active_turn,
        ) {
            Inspection::Stale => return Err(CommandLedgerError::Conflict.into()),
            Inspection::Skip => return Ok(None),
            Inspection::Ask => {}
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

// formal: no decision — Log a refused control and return its error.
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
