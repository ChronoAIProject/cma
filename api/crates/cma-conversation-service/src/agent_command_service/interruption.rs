use crate::resource_access::{CallerContext, ResourceCapability, ResourceTarget};
use crate::sandbox::Agent;

use super::super::{
    AgentCommand, AgentCommandService, AgentInput, AgentInputOrder, CommandAdmissionError,
    CommandLedgerError, CommandSubmission, CommandSubmissionSource, QueuedCancellationTarget,
    QueuedInterruptSubmission, TargetedControlError, TargetedControlReservation,
    TargetedControlSubmission,
};
use super::{
    AdmittedInterruptingMessage, InterruptingMessageReservation, InterruptingMessageStatusView,
    InterruptingMessageSubmission,
};

enum Successor {
    New(String),
    Queued(QueuedCancellationTarget),
}

impl AgentCommandService {
    pub async fn interrupt_with_message(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: InterruptingMessageSubmission,
    ) -> Result<InterruptingMessageStatusView, TargetedControlError> {
        // Keep the paired authorization and retry state off the caller's stack.
        Box::pin(self.submit_interruption(
            context,
            credential,
            source,
            TargetedControlSubmission {
                agent_id: submission.agent_id,
                target: submission.target,
                expected_agent_revision: submission.expected_agent_revision,
                command: AgentCommand::Interrupt,
                idempotency_key: submission.idempotency_key,
            },
            Successor::New(submission.text),
        ))
        .await
    }

    pub async fn interrupt_with_queued_message(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: QueuedInterruptSubmission,
    ) -> Result<InterruptingMessageStatusView, TargetedControlError> {
        submission.source.fingerprint(&submission.agent_id)?;
        if submission.source.response_id == submission.target.response_id {
            return Err(CommandLedgerError::Invalid.into());
        }
        Box::pin(self.submit_interruption(
            context,
            credential,
            source,
            TargetedControlSubmission {
                agent_id: submission.agent_id,
                target: submission.target,
                expected_agent_revision: submission.expected_agent_revision,
                command: AgentCommand::Interrupt,
                idempotency_key: submission.idempotency_key,
            },
            Successor::Queued(submission.source),
        ))
        .await
    }

    async fn submit_interruption(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: TargetedControlSubmission,
        successor: Successor,
    ) -> Result<InterruptingMessageStatusView, TargetedControlError> {
        let (control_submission, target) = submission.clone().into_command()?;
        let control = self
            .authorize_submission(context, credential, source, control_submission)
            .await?;
        let (message, queued) = match successor {
            Successor::New(text) => (
                AgentCommand::Message {
                    input: AgentInput::text(text),
                    order: AgentInputOrder::InterruptAfterTurn {
                        turn_sequence: target.turn_sequence,
                    },
                    metadata: Default::default(),
                },
                None,
            ),
            Successor::Queued(queued) => {
                let (message, original_deadline) = self
                    .queued_successor(&control.0, &context.actor, &queued, target.turn_sequence)
                    .await?;
                (message, Some((queued, original_deadline)))
            }
        };
        let retry_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let [(control_authority, command), (message_authority, message)] =
            Box::pin(self.prepare_paired_message(
                context,
                credential,
                source,
                control,
                CommandSubmission {
                    agent_id: submission.agent_id.clone(),
                    command: message,
                    idempotency_key: submission.idempotency_key,
                    expected_agent_revision: Some(submission.expected_agent_revision),
                    requested_model: None,
                },
            ))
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
        let queued = queued.map(|(source, original_deadline)| {
            if request.message.queue_deadline < original_deadline {
                request.message.queue_deadline = original_deadline;
            }
            request.scope_queued_key();
            source
        });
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
                    Box::pin(async {
                        match self
                            .reserve_interruption(&request, message_agent, false, queued.as_ref())
                            .await
                        {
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
                                self.reserve_interruption(&request, &agent, true, queued.as_ref())
                                    .await
                            }
                        }
                    }),
                ),
            )
            .await;
        // The pair has one commit and one target. Read its current policy
        // once, then check both permissions under their original deadlines.
        let operate = ResourceCapability::OperateAgent;
        let interact = ResourceCapability::Interact;
        self.with_authority_bound(
            &control_authority,
            operate,
            self.with_authority_bound(
                &message_authority,
                interact,
                self.access.validate_paired_read_result(
                    &target,
                    (&control_authority, operate),
                    (&message_authority, interact),
                ),
            ),
        )
        .await??
        .map_err(CommandAdmissionError::from)?;
        let result = result???;
        let result = request.replay(result.control, result.message)?;
        self.notify_new_cancel(&request.control.command.envelope, &result.control.record)
            .await;
        Ok(result.into())
    }

    async fn reserve_interruption(
        &self,
        request: &InterruptingMessageReservation,
        agent: &Agent,
        recovering: bool,
        queued: Option<&QueuedCancellationTarget>,
    ) -> Result<AdmittedInterruptingMessage, TargetedControlError> {
        // Even a recovered control must prove both halves of the original pair.
        self.inspect_response_control(&request.control, agent, recovering)
            .await?;
        if let Some(source) = queued {
            return self.reserve_queued_successor(request, source).await;
        }
        Ok(self
            .store
            .reserve_interrupting_message(request.clone())
            .await?)
    }
}
