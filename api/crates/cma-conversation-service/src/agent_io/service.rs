use std::collections::BTreeMap;

use crate::agent_operation_service::{AgentMessageOutcome, AgentOperationReceipt, AgentOperationService};
use crate::operation_admission::rules::{
    command_evidence, control_dispatch_result, message_route, CommandEvidence, MessageRoute,
};
use layer2_core::sandbox::agent_io::{
    agent_input_into_text, AdmittedAgentCommand, AgentCommand, AgentCommandPolicy, AgentInput,
    AgentInputOrder,
};
use layer2_core::sandbox::{AgentApprovalDecision, AgentOperationError};
use layer2_core::{AgentId, Caller};

impl AgentOperationService {
    /// Common typed entry point for interaction adapters. The authenticated
    /// caller is supplied separately from untrusted intent and checked again
    /// against retained ownership and dispatch fences by each operation.
    // formal: core — Route the original caller and command without an admitted receipt. | operation_admission::rules::command_evidence
    pub async fn execute_command(
        &self,
        caller: &Caller,
        id: &AgentId,
        command: AgentCommand,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        self.execute_input(caller, id, command, None).await
    }

    // formal: core — Require the original durable evidence before executing event or task input. | operation_admission::rules::command_evidence
    pub(super) async fn execute_input(
        &self,
        caller: &Caller,
        id: &AgentId,
        command: AgentCommand,
        admitted: Option<&AdmittedAgentCommand>,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        self.require_owner_authority(caller)?;
        command_evidence(
            CommandEvidence::ExternalEvent,
            command.external_event(),
            self.execution_authority.as_ref(),
        )
        .map_err(|detail| AgentOperationError::InvalidRequest(detail.into()))?;
        match command.canonical()? {
            AgentCommand::Message {
                input,
                order,
                metadata,
            } => {
                let task_acceptance = input.task_acceptance.clone();
                command_evidence(
                    CommandEvidence::TaskAcceptance,
                    task_acceptance.as_ref(),
                    self.command_claim.as_ref(),
                )
                .map_err(|detail| AgentOperationError::InvalidRequest(detail.into()))?;
                let text = agent_input_into_text(input)?;
                match message_route(order) {
                    MessageRoute::Refuse(detail) => Err(AgentOperationError::InvalidRequest(detail.into())),
                    MessageRoute::Submit => {
                        self.execute_message(caller, id, text, metadata, task_acceptance.as_ref())
                            .await
                    }
                    MessageRoute::Linear(turn_sequence) => self
                        .execute_linear_message(
                            caller,
                            id,
                            text,
                            turn_sequence,
                            metadata,
                            task_acceptance.as_ref(),
                        )
                        .await
                        .map(AgentMessageOutcome::Dispatched),
                }
            }
            AgentCommand::Steer { input } => self
                .execute_steer(caller, id, agent_input_into_text(input)?)
                .await
                .map(AgentMessageOutcome::Dispatched),
            AgentCommand::Interrupt => self
                .execute_interrupt(caller, id, admitted)
                .await
                .map(AgentMessageOutcome::Dispatched),
            AgentCommand::AnswerApproval {
                approval_id,
                decision,
            } => self
                .execute_approval(caller, id, approval_id, decision)
                .await
                .map(AgentMessageOutcome::Dispatched),
        }
    }

    // formal: core — Submit the caller's exact text as an ordinary command. | operation_admission::rules::command_evidence
    pub async fn send_message(
        &self,
        caller: &Caller,
        id: &AgentId,
        text: String,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        self.execute_command(caller, id, AgentCommand::message(text))
            .await
    }

    // formal: core — Retain the supplied previous turn and metadata and require a dispatched result. | operation_admission::rules::control_dispatch_result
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

    // formal: core — Retain the exact steering text and require a dispatched result. | operation_admission::rules::control_dispatch_result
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

    // formal: core — Interrupt the specified Agent and require a dispatched result. | operation_admission::rules::control_dispatch_result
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

    // formal: core — Retain the exact approval identity and decision and require a dispatched result. | operation_admission::rules::control_dispatch_result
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

// formal: core — Return the original dispatch receipt or refuse the queued outcome. | operation_admission::rules::control_dispatch_result
fn dispatched(outcome: AgentMessageOutcome) -> Result<AgentOperationReceipt, AgentOperationError> {
    let receipt = match outcome {
        AgentMessageOutcome::Dispatched(receipt) => Some(receipt),
        AgentMessageOutcome::Queued { .. } => None,
    };
    control_dispatch_result(receipt).map_err(|detail| AgentOperationError::Corrupt(detail.into()))
}
