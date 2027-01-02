use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_canonical_command, CanonicalInput, CanonicalOrder, CanonicalRefusal,
};
use sha2::{Digest, Sha256};

use super::super::{AgentOperationError, AgentOperationIntent};
use super::input::{invalid, AgentInputPolicy};

pub use cma_conversation_types::sandbox::agent_io::{AgentCommand, AgentInputOrder};

pub trait AgentCommandPolicy {
    fn canonical(&self) -> Result<AgentCommand, AgentOperationError>;
    fn fingerprint(&self) -> Result<String, AgentOperationError>;
}

impl AgentCommandPolicy for AgentCommand {
    // formal: open — Check the original answer context, metadata and order before validating its exact input. | cma_operation_runner::fenced_timeout::turn_rules::turn_canonical_command
    fn canonical(&self) -> Result<Self, AgentOperationError> {
        super::AnswerContext::from_command(self)
            .map_err(|_| invalid("answer context is invalid"))?;
        Ok(match self {
            Self::Message {
                input,
                order,
                metadata,
            } => {
                let lengths: Vec<_> = metadata
                    .iter()
                    .take(17)
                    .map(|(key, value)| (key.chars().count(), value.chars().count()))
                    .collect();
                require_canonical_input(CanonicalInput::Metadata(&lengths))?;
                let position = match *order {
                    AgentInputOrder::Append => CanonicalOrder::Append,
                    AgentInputOrder::AfterTurn { turn_sequence } => {
                        CanonicalOrder::At(turn_sequence)
                    }
                    AgentInputOrder::AfterLatestTurn { turn_sequence } => {
                        CanonicalOrder::Latest(turn_sequence)
                    }
                    AgentInputOrder::InterruptAfterTurn { turn_sequence } => {
                        CanonicalOrder::Interrupted(turn_sequence)
                    }
                };
                require_canonical_input(CanonicalInput::Order(position))?;
                Self::Message {
                    input: input.canonical()?,
                    order: *order,
                    metadata: metadata.clone(),
                }
            }
            Self::Steer { input } => {
                require_canonical_input(CanonicalInput::Steer {
                    task: input.task_acceptance.is_some(),
                    external: input.external_event().is_some(),
                })?;
                Self::Steer {
                    input: input.canonical()?,
                }
            }
            Self::Interrupt => Self::Interrupt,
            Self::AnswerApproval {
                approval_id,
                decision,
            } => {
                AgentOperationIntent::answer_approval(approval_id.clone(), *decision)
                    .map_err(|_| invalid("approval identity is invalid"))?;
                self.clone()
            }
        })
    }

    /// Stable across object-key order and equivalent adjacent text partitions.
    /// Attribution, credentials and transport timestamps are outside the input.
    fn fingerprint(&self) -> Result<String, AgentOperationError> {
        let value = serde_json::to_value(self.canonical()?)
            .map_err(|_| invalid("command cannot be encoded"))?;
        let mut bytes = b"cma.agent-command.v1\n".to_vec();
        write_canonical(&value, &mut bytes).map_err(|_| invalid("command cannot be encoded"))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

// formal: open — Preserve each exact invalid request result from the canonical rule.
fn require_canonical_input(input: CanonicalInput<'_>) -> Result<(), AgentOperationError> {
    turn_canonical_command(input).map_err(|error| {
        invalid(match error {
            CanonicalRefusal::Metadata => "turn metadata is invalid",
            CanonicalRefusal::PreviousTurn => "previous turn sequence is invalid",
            CanonicalRefusal::InterruptedTurn => "interrupted turn sequence is invalid",
            CanonicalRefusal::SteerTask => "task acceptance requires a new turn",
            CanonicalRefusal::SteerEvent => "external events require a message",
        })
    })
}

// Explicit recursive key ordering makes the persisted fingerprint independent
// of Rust field declaration order and dependency feature unification.
pub(super) fn write_canonical(
    value: &serde_json::Value,
    output: &mut Vec<u8>,
) -> Result<(), serde_json::Error> {
    use serde_json::Value;
    match value {
        Value::Object(object) => {
            output.push(b'{');
            let mut entries: Vec<_> = object.iter().collect();
            entries.sort_unstable_by_key(|(key, _)| *key);
            for (index, (key, value)) in entries.into_iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                serde_json::to_writer(&mut *output, key)?;
                output.push(b':');
                write_canonical(value, output)?;
            }
            output.push(b'}');
        }
        Value::Array(values) => {
            output.push(b'[');
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                write_canonical(value, output)?;
            }
            output.push(b']');
        }
        value => serde_json::to_writer(output, value)?,
    }
    Ok(())
}
