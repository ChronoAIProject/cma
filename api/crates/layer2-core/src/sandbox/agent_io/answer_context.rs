use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_answer_context, AnswerContextCheck, AnswerContextStep,
};
use serde::{Deserialize, Serialize};

use crate::sandbox::{Agent, AgentLogEntry, AgentStatus};

use super::{AgentCommand, AgentInputOrder, CommandLedgerError};

const ANSWER_SEQUENCE: &str = "cma.answer_sequence";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnswerContext {
    pub turn_sequence: u64,
    pub answer_sequence: u64,
}

impl AnswerContext {
    // formal: blocked — Check the retained turn and answer before admitting the command. | cross-crate call | Sandbox Domain proves answer_context_coordinates_valid. This function returns Invalid for a refusal. | sandbox::agent_io::external_event_tests::external_context_limits_preserve_the_existing_runtime_input_bound
    pub fn validate(&self) -> Result<(), CommandLedgerError> {
        if cma_sandbox_domain::answer_context::answer_context_coordinates_valid(
            self.turn_sequence,
            self.answer_sequence,
        ) {
            Ok(())
        } else {
            Err(CommandLedgerError::Invalid)
        }
    }

    pub fn bind(self, command: &mut AgentCommand) -> Result<(), CommandLedgerError> {
        self.validate()?;
        let AgentCommand::Message {
            order, metadata, ..
        } = command
        else {
            return Err(CommandLedgerError::Invalid);
        };
        if metadata.contains_key(ANSWER_SEQUENCE) {
            return Err(CommandLedgerError::Invalid);
        }
        *order = AgentInputOrder::AfterTurn {
            turn_sequence: Some(self.turn_sequence),
        };
        metadata.insert(ANSWER_SEQUENCE.into(), self.answer_sequence.to_string());
        Ok(())
    }

    // formal: open — Preserve the original answer context's explicit Turn and canonical decimal before checking both coordinates. | cma_operation_runner::fenced_timeout::turn_rules::turn_answer_context
    pub fn from_command(command: &AgentCommand) -> Result<Option<Self>, CommandLedgerError> {
        let (answer, predecessor) = match command {
            AgentCommand::Message {
                order, metadata, ..
            } => {
                let predecessor = match order {
                    AgentInputOrder::AfterTurn { turn_sequence } => *turn_sequence,
                    _ => None,
                };
                (
                    metadata.get(ANSWER_SEQUENCE).map(String::as_str),
                    predecessor,
                )
            }
            _ => (None, None),
        };
        let (turn_sequence, value) = match turn_answer_context(AnswerContextCheck::Stored {
            answer,
            predecessor,
        }) {
            AnswerContextStep::Absent => return Ok(None),
            AnswerContextStep::Parse { turn, value } => (turn, value),
            _ => return Err(CommandLedgerError::Invalid),
        };
        let decoded = value
            .parse::<u64>()
            .ok()
            .map(|sequence| (sequence, sequence.to_string()));
        let check = AnswerContextCheck::Decimal {
            stored: value,
            decoded: decoded
                .as_ref()
                .map(|(sequence, rendered)| (*sequence, rendered.as_str())),
        };
        let AnswerContextStep::Validate(answer_sequence) = turn_answer_context(check) else {
            return Err(CommandLedgerError::Invalid);
        };
        let context = Self {
            turn_sequence,
            answer_sequence,
        };
        context.validate()?;
        Ok(Some(context))
    }
}

pub fn answer_context_for_log(
    agent: &Agent,
    entries: &[AgentLogEntry],
) -> Result<Option<AnswerContext>, CommandLedgerError> {
    let projection = crate::sandbox::agent_reads_fold::fold_agent_log(agent, entries)
        .map_err(|_| CommandLedgerError::Corrupt)?;
    Ok(projection.transcript.turns.last().and_then(|turn| {
        turn.final_answer().map(|answer| AnswerContext {
            turn_sequence: turn.turn_sequence,
            answer_sequence: answer.sequence,
        })
    }))
}

pub fn admission_predecessor(
    command: &AgentCommand,
) -> Result<Option<(u64, Option<AnswerContext>)>, CommandLedgerError> {
    if let Some(answer) = AnswerContext::from_command(command)? {
        return Ok(Some((answer.turn_sequence, Some(answer))));
    }
    Ok(match command {
        AgentCommand::Message {
            order: AgentInputOrder::AfterLatestTurn { turn_sequence },
            ..
        } => Some((*turn_sequence, None)),
        _ => None,
    })
}

pub fn require_idle_predecessor(
    agent: &Agent,
    waiting: u64,
    matches_history: bool,
) -> Result<(), CommandLedgerError> {
    if !matches_history
        || waiting != 0
        || agent.status != AgentStatus::Ready
        || agent.conversation.active_turn.is_some()
        || agent
            .conversation
            .queued_messages
            .iter()
            .any(|message| message.state != crate::sandbox::QueuedMessageState::Delivered)
    {
        return Err(CommandLedgerError::NotAdmissible);
    }
    Ok(())
}
