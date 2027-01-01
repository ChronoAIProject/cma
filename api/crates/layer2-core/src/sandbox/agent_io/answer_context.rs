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

    pub fn from_command(command: &AgentCommand) -> Result<Option<Self>, CommandLedgerError> {
        let AgentCommand::Message {
            order, metadata, ..
        } = command
        else {
            return Ok(None);
        };
        let Some(sequence) = metadata.get(ANSWER_SEQUENCE) else {
            return Ok(None);
        };
        let AgentInputOrder::AfterTurn {
            turn_sequence: Some(turn_sequence),
        } = order
        else {
            return Err(CommandLedgerError::Invalid);
        };
        let answer_sequence = sequence
            .parse::<u64>()
            .map_err(|_| CommandLedgerError::Invalid)?;
        if sequence != &answer_sequence.to_string() {
            return Err(CommandLedgerError::Invalid);
        }
        let context = Self {
            turn_sequence: *turn_sequence,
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
