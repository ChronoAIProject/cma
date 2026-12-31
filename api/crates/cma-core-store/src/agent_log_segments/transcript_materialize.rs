//! Materialize certified transcript content at its existing watermark.
use layer2_core::sandbox::{
    store::SandboxStoreError, AgentLogEntry, AgentLogKind, AgentLogTurnFacts,
    AgentTranscriptMessage, AgentTranscriptRole, AgentTranscriptTurn,
};

pub mod messages;
pub mod rules;

use crate::agent_log_reader_rules::bounded_read_bytes;
use messages::{message_action, message_bytes, MessageAction, TranscriptEvent};

pub struct TranscriptHeaderRequest<'a> {
    facts: &'a AgentLogTurnFacts,
    owner: u64,
    sequences: Vec<u64>,
}

impl<'a> TranscriptHeaderRequest<'a> {
    // formal: core — Validate the original domain facts, then select their exact source positions. | Layer 2 turn facts | AgentLogTurnFacts::validate, rules::header_points
    pub fn new(facts: &'a AgentLogTurnFacts, through: u64) -> Result<Self, SandboxStoreError> {
        facts.validate(through).map_err(|_| corrupt())?;
        let owner = facts.owner_sequence.ok_or_else(corrupt)?;
        let sequences = rules::header_points(
            facts.turn_sequence,
            owner,
            facts.metadata_sequence,
            facts.end_sequence,
        );
        Ok(Self {
            facts,
            owner,
            sequences,
        })
    }

    // formal: no decision — Borrow the source positions carried by this request.
    pub fn source_points(&self) -> &[u64] {
        &self.sequences
    }

    // formal: open — Verify original row identity and preserve exact transcript header and outcome.
    pub fn materialize(
        self,
        rows: &[AgentLogEntry],
        watermark: u64,
    ) -> Result<AgentTranscriptTurn, SandboxStoreError> {
        let Self { facts, owner, .. } = self;
        let start = rows
            .iter()
            .find(|row| row.seq == facts.turn_sequence)
            .ok_or_else(corrupt)?;
        if !matches!(&start.kind, AgentLogKind::TurnStarted { turn_sequence, origin_key, model }
        if *turn_sequence == facts.turn_sequence && origin_key == &facts.origin_key && model == &facts.model)
            || start.appended_at != facts.started_at
        {
            return Err(corrupt());
        }
        let owner = rows
            .iter()
            .find(|row| row.seq == owner)
            .ok_or_else(corrupt)?;
        let AgentLogKind::OwnerMessage { content } = &owner.kind else {
            return Err(corrupt());
        };
        let mut metadata = Default::default();
        if let Some(seq) = facts.metadata_sequence {
            let row = rows.iter().find(|row| row.seq == seq).ok_or_else(corrupt)?;
            let AgentLogKind::TurnMetadataSet {
                turn_sequence,
                metadata: value,
            } = &row.kind
            else {
                return Err(corrupt());
            };
            if *turn_sequence != facts.turn_sequence {
                return Err(corrupt());
            }
            if seq <= watermark {
                metadata = value.clone();
            }
        }
        if let Some(seq) = facts.end_sequence {
            let row = rows.iter().find(|row| row.seq == seq).ok_or_else(corrupt)?;
            use layer2_core::sandbox::AgentTurnOutcome as Outcome;
            let valid = match (&row.kind, &facts.outcome) {
                (AgentLogKind::TurnCompleted { turn_sequence }, Outcome::Completed { at }) => {
                    *turn_sequence == facts.turn_sequence
                        && at == &row.appended_at
                        && facts.source_completed
                }
                (AgentLogKind::TurnCompleted { turn_sequence }, Outcome::Failed { at, .. }) => {
                    *turn_sequence == facts.turn_sequence
                        && at == &row.appended_at
                        && facts.source_completed
                        && facts.lost_frames > 0
                }
                (
                    AgentLogKind::TurnFailed {
                        turn_sequence,
                        failure,
                    },
                    Outcome::Failed {
                        at,
                        failure: actual,
                    },
                ) => {
                    *turn_sequence == facts.turn_sequence
                        && at == &row.appended_at
                        && failure == actual
                }
                (AgentLogKind::TurnInterrupted { turn_sequence }, Outcome::Interrupted { at }) => {
                    *turn_sequence == facts.turn_sequence && at == &row.appended_at
                }
                _ => false,
            };
            if !valid {
                return Err(corrupt());
            }
        }
        let outcome = if facts.end_sequence.is_some_and(|seq| seq > watermark) {
            layer2_core::sandbox::AgentTurnOutcome::Active
        } else {
            facts.outcome.clone()
        };
        Ok(AgentTranscriptTurn {
            retained_output: layer2_core::sandbox::AgentRetainedOutputAvailability::from_outcome(
                &outcome,
            ),
            turn_sequence: facts.turn_sequence,
            started_at: facts.started_at.clone(),
            origin_key: facts.origin_key.clone(),
            owner_message: content.clone(),
            agent_messages: vec![],
            messages: if owner.seq < facts.turn_sequence {
                vec![AgentTranscriptMessage {
                    sequence: owner.seq,
                    role: AgentTranscriptRole::Owner,
                    content: content.clone(),
                    appended_at: owner.appended_at.clone(),
                }]
            } else {
                vec![]
            },
            metadata,
            outcome,
        })
    }
}

// formal: core — Admit the exact original message prefix within the encoded byte budget. | JSON serialization and Layer 2 events | messages::message_action, messages::message_bytes, bounded_read_bytes
pub fn append(
    facts: &AgentLogTurnFacts,
    turn: &mut AgentTranscriptTurn,
    entries: Vec<AgentLogEntry>,
    budget: usize,
) -> Result<usize, SandboxStoreError> {
    let mut bytes = serde_json::to_vec(turn).map_err(|_| corrupt())?.len();
    if bounded_read_bytes(0, bytes, budget).is_none() {
        return Err(SandboxStoreError::AgentLogCapacityExceeded);
    }
    let mut admitted = 0;
    for entry in entries {
        let event = match entry.kind {
            AgentLogKind::OwnerMessage { content } => TranscriptEvent::Owner(content),
            AgentLogKind::AgentMessage { content } => TranscriptEvent::Agent(content),
            AgentLogKind::TurnStarted { turn_sequence, .. } => {
                TranscriptEvent::Start(turn_sequence)
            }
            _ => TranscriptEvent::Other,
        };
        let (role, content) =
            match message_action(facts.turn_sequence, facts.end_sequence, entry.seq, event) {
                MessageAction::Owner(content) => (AgentTranscriptRole::Owner, content),
                MessageAction::Agent(content) => (AgentTranscriptRole::Agent, content),
                MessageAction::Corrupt => return Err(corrupt()),
                MessageAction::Skip => {
                    admitted += 1;
                    continue;
                }
            };
        let message = AgentTranscriptMessage {
            sequence: entry.seq,
            role,
            content,
            appended_at: entry.appended_at,
        };
        let object = serde_json::to_vec(&message).map_err(|_| corrupt())?.len();
        let has_messages = !turn.messages.is_empty();
        let mirror = if role == AgentTranscriptRole::Agent {
            Some((
                serde_json::to_vec(&message.content)
                    .map_err(|_| corrupt())?
                    .len(),
                !turn.agent_messages.is_empty(),
            ))
        } else {
            None
        };
        let next = message_bytes(bytes, object, has_messages, mirror).unwrap_or_else(|| {
            // Retain the original arithmetic on an unrepresentable encoded total.
            let mut added = object + usize::from(has_messages);
            if let Some((text, has_agent_messages)) = mirror {
                added += text + usize::from(has_agent_messages);
            }
            bytes + added
        });
        if bounded_read_bytes(0, next, budget).is_none() {
            break;
        }
        bytes = next;
        if role == AgentTranscriptRole::Agent {
            turn.agent_messages.push(message.content.clone());
        }
        turn.messages.push(message);
        admitted += 1;
    }
    Ok(admitted)
}

// formal: no decision — Construct the existing transcript integrity error.
fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("transcript evidence does not match its certified source".into())
}
