use crate::resource_access::{CallerContext, ResourceCapability, ResourceTarget};
use crate::sandbox::Agent;

use super::super::{
    AgentCommand, AgentCommandService, AgentInput, AgentInputOrder, CommandAdmissionError,
    CommandLedgerError, CommandSubmission, CommandSubmissionSource, TargetedControlError,
    TargetedControlReservation, TargetedControlSubmission,
};
use super::{
    AdmittedInterruptingMessage, InterruptingMessageReservation, InterruptingMessageStatusView,
    InterruptingMessageSubmission,
};

impl AgentCommandService {
    pub async fn interrupt_with_message(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: InterruptingMessageSubmission,
    ) -> Result<InterruptingMessageStatusView, TargetedControlError> {
        let (control_submission, target) = TargetedControlSubmission {
            agent_id: submission.agent_id.clone(),
            target: submission.target.clone(),
            expected_agent_revision: submission.expected_agent_revision,
            command: AgentCommand::Interrupt,
            idempotency_key: submission.idempotency_key.clone(),
        }
        .into_command()?;
        let control = self
            .authorize_submission(context, credential, source, control_submission)
            .await?;
        let retry_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let [(control_authority, command), (message_authority, message)] = self
            .prepare_paired_message(
                context,
                credential,
                source,
                control,
                CommandSubmission {
                    agent_id: submission.agent_id.clone(),
                    command: AgentCommand::Message {
                        input: AgentInput::text(submission.text),
                        order: AgentInputOrder::InterruptAfterTurn {
                            turn_sequence: submission.target.turn_sequence,
                        },
                        metadata: Default::default(),
                    },
                    idempotency_key: submission.idempotency_key,
                    expected_agent_revision: Some(submission.expected_agent_revision),
                    requested_model: None,
                },
            )
            .await?;
        let mut control =
            TargetedControlReservation::from_prepared(&control_authority, command, target)?;
        control.revision_policy = super::super::ControlRevisionPolicy::PairedInterrupt;
        control.retry_deadline = Some(retry_deadline);
        // Independently authorize both capabilities; a concurrent resource
        // revision cannot mix snapshots into a paired reservation.
        let message_agent = message_authority
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        if message_agent.created_at != control.agent_created_at {
            return Err(CommandLedgerError::Conflict.into());
        }
        let mut request = InterruptingMessageReservation { control, message };
        request.validate()?;
        let target = ResourceTarget::Agent {
            agent_id: submission.agent_id,
        };
        let result = self
            .with_authority_bound(
                &control_authority,
                ResourceCapability::OperateAgent,
                self.with_authority_bound(
                    &message_authority,
                    ResourceCapability::Interact,
                    async {
                        match self.reserve_interruption(&request, message_agent).await {
                            Ok(result) => Ok::<_, TargetedControlError>(result),
                            Err(error) => {
                                let agent = self
                                    .refresh_interrupt_observation(
                                        &control_authority,
                                        &target,
                                        &mut request.control,
                                        error,
                                    )
                                    .await?;
                                request.message.require_current_authority()?;
                                self.reserve_interruption(&request, &agent).await
                            }
                        }
                    },
                ),
            )
            .await;
        let validated = || -> Result<_, TargetedControlError> {
            let pair = result???;
            Ok(request.replay(pair.control, pair.message)?)
        };
        let result = validated();
        if let Ok(pair) = &result {
            if pair.message.receipt.envelope.command_id == request.message.envelope.command_id
                && pair.message.receipt.response_id == request.message.response_id
            {
                self.confirm_fresh_receipt(
                    &request.control.command.envelope.command_id,
                    &pair.control.record,
                    [
                        request.control.command.authority_deadline,
                        request.message.authority_deadline,
                    ]
                    .into_iter()
                    .flatten()
                    .min(),
                );
            }
        }
        // The pair has one commit and one target. Read its current policy
        // once, then check both permissions under their original deadlines.
        let operate = ResourceCapability::OperateAgent;
        let interact = ResourceCapability::Interact;
        self.with_authority_bound(&control_authority, operate, async {
            let current = self
                .access
                .current_read_snapshot(&control_authority, &target, operate)
                .await?;
            self.with_authority_bound(
                &message_authority,
                interact,
                self.access.validate_current_read_snapshot(
                    &message_authority,
                    &target,
                    interact,
                    &current,
                ),
            )
            .await??;
            Ok::<_, CommandAdmissionError>(())
        })
        .await??;
        let result = result?;
        self.notify_new_cancel(&request.control.command.envelope, &result.control.record)
            .await;
        Ok(result.into())
    }

    async fn reserve_interruption(
        &self,
        request: &InterruptingMessageReservation,
        agent: &Agent,
    ) -> Result<AdmittedInterruptingMessage, TargetedControlError> {
        // Even a recovered control must prove both halves of the original pair.
        self.inspect_response_control(&request.control, agent)
            .await?;
        Ok(self
            .store
            .reserve_interrupting_message(request.clone())
            .await?)
    }
}
