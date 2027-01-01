use super::*;

impl AgentCommandService {
    pub async fn admit_targeted_control(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: TargetedControlSubmission,
    ) -> Result<TargetedControlStatusView, CommandAdmissionError> {
        let (authorized, request) = self
            .prepare_targeted(context, credential, source, submission)
            .await?;
        let target = ResourceTarget::Agent {
            agent_id: request.command.envelope.agent_id.clone(),
        };
        let capability = command_capability(&request.command.envelope.command);
        let result = self
            .with_authority_bound(
                &authorized,
                capability,
                self.store.reserve_targeted_control(request.clone()),
            )
            .await;
        self.fence(&authorized, &target, capability).await?;
        let result = result??;
        let result = request.replay(result.record, Some(result.binding))?;
        self.notify_new_cancel(&request.command.envelope, &result.record)
            .await;
        Ok(TargetedControlStatusView::from_record(&result))
    }

    pub async fn lookup_targeted_control(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: TargetedControlSubmission,
    ) -> Result<Option<TargetedControlStatusView>, CommandAdmissionError> {
        let (authorized, request) = self
            .prepare_targeted(context, credential, source, submission)
            .await?;
        let target = ResourceTarget::Agent {
            agent_id: request.command.envelope.agent_id.clone(),
        };
        let capability = command_capability(&request.command.envelope.command);
        let result = self
            .with_authority_bound(
                &authorized,
                capability,
                self.store.lookup_targeted_control(request.clone()),
            )
            .await;
        self.fence(&authorized, &target, capability).await?;
        let Some(result) = result?? else {
            return Ok(None);
        };
        let result = request.replay(result.record, Some(result.binding))?;
        Ok(Some(TargetedControlStatusView::from_record(&result)))
    }

    pub(super) async fn prepare_targeted(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: TargetedControlSubmission,
    ) -> Result<(AuthorizedResource, TargetedControlReservation), CommandAdmissionError> {
        let (submission, target) = targeted_command(submission)?;
        let (authorized, command) = self
            .prepare(context, credential, source, submission)
            .await?;
        let request = TargetedControlReservation::from_prepared(&authorized, command, target)?;
        Ok((authorized, request))
    }
}

/// The ordinary command of a control and the response it names.
pub(super) fn targeted_command(
    control: TargetedControlSubmission,
) -> Result<(CommandSubmission, TargetedResponse), CommandLedgerError> {
    control.target.fingerprint(
        &control.agent_id,
        control.expected_agent_revision,
        &control.command,
    )?;
    Ok((
        CommandSubmission {
            agent_id: control.agent_id,
            command: control.command,
            idempotency_key: control.idempotency_key,
            expected_agent_revision: Some(control.expected_agent_revision),
            requested_model: None,
        },
        control.target,
    ))
}
