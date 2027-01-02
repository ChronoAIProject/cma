use cma_operation_runner::fenced_timeout::turn_input_rules::{
    TurnCanonicalInput, TurnInputAction, TurnInputObservation, TurnInputOrder, turn_input_route,
};

use crate::sandbox::agent_io::AgentCommandPolicy as _;
use std::collections::BTreeMap;

use crate::sandbox::task_acceptance::TaskAcceptanceIntent;
use crate::{AgentId, Caller};

use super::super::{
    AgentApprovalDecision, AgentMessageOutcome, AgentOperationError, AgentOperationReceipt,
    AgentOperationService,
};
use super::{AgentCommand, AgentInput, AgentInputOrder};

impl crate::sandbox::AgentReadService {
    /// Replay the common public projection under the same lineage checks and
    /// log-integrity rules used for history. This never reads the live lane.
    pub async fn events(
        &self,
        caller: &Caller,
        id: &AgentId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<super::AgentEvent>, crate::sandbox::AgentReadError> {
        Ok(self
            .log(caller, id, after, limit)
            .await?
            .into_iter()
            .filter_map(|entry| super::AgentEvent::try_from(entry).ok())
            .collect())
    }
}

impl AgentOperationService {
    /// Common typed entry point for interaction adapters. The authenticated
    /// caller is supplied separately from untrusted intent and checked again
    /// against retained ownership and dispatch fences by each operation.
    pub async fn execute_command(
        &self,
        caller: &Caller,
        id: &AgentId,
        command: AgentCommand,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        self.execute_input(caller, id, command, None).await
    }

    // formal: blocked — Wait for the selected original command executor. | message, linear, steer, Interrupt and approval dispatch awaits | turn_input_route keeps the command and refusal order. Canonicalization and the text adapter retain their synchronous validation. | sandbox::agent_reads_tests::command_admission_tests::execution::shared_admin_executes_once_with_actual_actor_and_retained_owner
    pub(super) async fn execute_input(
        &self,
        caller: &Caller,
        id: &AgentId,
        command: AgentCommand,
        admitted: Option<&super::AdmittedAgentCommand>,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        self.require_owner_authority(caller)?;
        if let TurnInputAction::ExternalRequiresExecution =
            turn_input_route::<(), (), (), (), ()>(TurnInputObservation::Entry {
                external_event: command.external_event().is_some(),
                durable_execution: self.execution_authority.is_some(),
            })
        {
            return Err(super::input::invalid(
                "external events require durable command execution",
            ));
        }

        type InputRead = TurnInputObservation<
            AgentInput,
            BTreeMap<String, String>,
            TaskAcceptanceIntent,
            AgentApprovalDecision,
            AgentOperationError,
        >;
        type Action = TurnInputAction<
            AgentInput,
            BTreeMap<String, String>,
            TaskAcceptanceIntent,
            AgentApprovalDecision,
            AgentOperationError,
        >;

        let selected = turn_input_route(InputRead::Canonical {
            command: command.canonical().map(canonical_input),
            held: self.command_claim.is_some(),
        });
        let selected = match selected {
            Action::ReadMessageText(input, order, metadata, task) => {
                turn_input_route(InputRead::MessageText {
                    text: super::input::into_text(input),
                    order,
                    metadata,
                    task,
                })
            }
            Action::ReadSteerText(input) => {
                turn_input_route(InputRead::SteerText(super::input::into_text(input)))
            }
            ready => ready,
        };

        match selected {
            Action::Message(text, metadata, task) => {
                self.execute_message(caller, id, text, metadata, task.as_ref())
                    .await
            }
            Action::Linear(text, sequence, metadata, task) => self
                .execute_linear_message(caller, id, text, sequence, metadata, task.as_ref())
                .await
                .map(AgentMessageOutcome::Dispatched),
            Action::Steer(text) => self
                .execute_steer(caller, id, text)
                .await
                .map(AgentMessageOutcome::Dispatched),
            Action::Interrupt => self
                .execute_interrupt(caller, id, admitted)
                .await
                .map(AgentMessageOutcome::Dispatched),
            Action::Approval(approval_id, decision) => self
                .execute_approval(caller, id, approval_id, decision)
                .await
                .map(AgentMessageOutcome::Dispatched),
            Action::Error(error) => Err(error),
            Action::TaskRequiresClaim => Err(super::input::invalid(
                "task acceptance requires durable admission",
            )),
            Action::ConditionalRequiresAdmission => Err(super::input::invalid(
                "conditional input requires durable admission",
            )),
            Action::Canonicalize
            | Action::ReadMessageText(..)
            | Action::ReadSteerText(_)
            | Action::ExternalRequiresExecution => {
                unreachable!("Turn input was already canonicalized and read")
            }
        }
    }

    pub async fn send_message(
        &self,
        caller: &Caller,
        id: &AgentId,
        text: String,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        self.execute_command(caller, id, AgentCommand::message(text))
            .await
    }

    pub async fn send_linear_message(
        &self,
        caller: &Caller,
        id: &AgentId,
        text: String,
        previous_turn_sequence: Option<u64>,
        metadata: BTreeMap<String, String>,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        dispatched(
            self.execute_command(
                caller,
                id,
                AgentCommand::Message {
                    input: AgentInput::text(text),
                    order: AgentInputOrder::AfterTurn {
                        turn_sequence: previous_turn_sequence,
                    },
                    metadata,
                },
            )
            .await?,
        )
    }

    pub async fn steer(
        &self,
        caller: &Caller,
        id: &AgentId,
        text: String,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        dispatched(
            self.execute_command(
                caller,
                id,
                AgentCommand::Steer {
                    input: AgentInput::text(text),
                },
            )
            .await?,
        )
    }

    pub async fn interrupt(
        &self,
        caller: &Caller,
        id: &AgentId,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        dispatched(
            self.execute_command(caller, id, AgentCommand::Interrupt)
                .await?,
        )
    }

    pub async fn answer_approval(
        &self,
        caller: &Caller,
        id: &AgentId,
        approval_id: String,
        decision: AgentApprovalDecision,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        dispatched(
            self.execute_command(
                caller,
                id,
                AgentCommand::AnswerApproval {
                    approval_id,
                    decision,
                },
            )
            .await?,
        )
    }
}

// formal: open — Project every canonical command variant and exact order into the checked input rule. | cma_operation_runner::fenced_timeout::turn_input_rules::turn_input_route
fn canonical_input(
    command: AgentCommand,
) -> TurnCanonicalInput<
    AgentInput,
    BTreeMap<String, String>,
    TaskAcceptanceIntent,
    AgentApprovalDecision,
> {
    match command {
        AgentCommand::Message {
            input,
            order,
            metadata,
        } => {
            let task = input.task_acceptance.clone();
            let order = match order {
                AgentInputOrder::Append => TurnInputOrder::Append,
                AgentInputOrder::AfterTurn { turn_sequence } => {
                    TurnInputOrder::Linear(turn_sequence)
                }
                AgentInputOrder::AfterLatestTurn { turn_sequence } => {
                    TurnInputOrder::Conditional(turn_sequence)
                }
                AgentInputOrder::InterruptAfterTurn { turn_sequence } => {
                    TurnInputOrder::InterruptAfter(turn_sequence)
                }
            };
            TurnCanonicalInput::Message(input, order, metadata, task)
        }
        AgentCommand::Steer { input } => TurnCanonicalInput::Steer(input),
        AgentCommand::Interrupt => TurnCanonicalInput::Interrupt,
        AgentCommand::AnswerApproval {
            approval_id,
            decision,
        } => TurnCanonicalInput::Approval(approval_id, decision),
    }
}

fn dispatched(outcome: AgentMessageOutcome) -> Result<AgentOperationReceipt, AgentOperationError> {
    match outcome {
        AgentMessageOutcome::Dispatched(receipt) => Ok(receipt),
        AgentMessageOutcome::Queued { .. } => Err(AgentOperationError::Corrupt(
            "a control or linear input was incorrectly queued".into(),
        )),
    }
}
