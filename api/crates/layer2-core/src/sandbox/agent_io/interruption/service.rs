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
        let request = InterruptingMessageReservation { control, message };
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
                        let initial = self.reserve_interruption(&request, message_agent).await;
                        let Err(TargetedControlError::Admission(CommandAdmissionError::Ledger(
                            CommandLedgerError::Conflict,
                        ))) = &initial
                        else {
                            return initial;
                        };
                        // A concurrent output can advance the Agent during either
                        // authorization or the transaction. Refresh only the internal
                        // observation, never the intent or its authority deadline.
                        let current = self
                            .access
                            .current_read_snapshot(
                                &control_authority,
                                &target,
                                ResourceCapability::OperateAgent,
                            )
                            .await
                            .map_err(CommandAdmissionError::from)?;
                        let agent = current
                            .lineage
                            .agent
                            .as_ref()
                            .ok_or(CommandLedgerError::Corrupt)?;
                        if agent.revision <= request.control.command.expected_agent_revision {
                            return initial;
                        }
                        let mut recovery = request.clone();
                        recovery.control.observed_agent_revision = agent.revision;
                        recovery.validate_current(agent, &current.lineage.sandbox)?;
                        self.reserve_interruption(&recovery, agent).await
                    },
                ),
            )
            .await;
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
