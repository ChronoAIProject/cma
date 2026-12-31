//! Materialize certified transcript content at its existing watermark.
use layer2_core::sandbox::{
    store::SandboxStoreError, AgentLogEntry, AgentLogKind, AgentLogTurnFacts,
    AgentTranscriptMessage, AgentTranscriptRole, AgentTranscriptTurn, AgentTurnOutcome,
};

pub mod header;
pub mod messages;
pub mod rules;

use crate::agent_log_reader_rules::bounded_read_bytes;
use header::{source_index, start_matches, terminal_matches, visibility, End, Ending, Start};
use messages::{message_action, message_bytes, MessageAction, TranscriptEvent};

pub struct TranscriptHeaderRequest<'a> {
    facts: &'a AgentLogTurnFacts,
    owner: u64,
    sequences: Vec<u64>,
}

impl<'a> TranscriptHeaderRequest<'a> {
    // formal: core — Validate the original domain facts, then select their exact source positions. | Layer 2 turn facts | Call AgentLogTurnFacts::validate and require the stored owner position before selecting the recorded positions. | agent_log_segments::transcript_materialize::rules::header_points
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

    // formal: core — Verify original rows before projecting the exact transcript header. | Layer 2 event and outcome types | Resolve the original row positions and validate start, owner, metadata and terminal evidence. Use the visibility result for metadata, outcome and owner echo. | agent_log_segments::transcript_materialize::header::visibility
    pub fn materialize(
        self,
        rows: &[AgentLogEntry],
        watermark: u64,
    ) -> Result<AgentTranscriptTurn, SandboxStoreError> {
        let Self { facts, owner, .. } = self;
        let positions: Vec<_> = rows.iter().map(|row| row.seq).collect();
        let start = &rows[source_index(&positions, facts.turn_sequence).ok_or_else(corrupt)?];
        let AgentLogKind::TurnStarted {
            turn_sequence,
            origin_key,
            model,
        } = &start.kind
        else {
            return Err(corrupt());
        };
        if !start_matches(
            Start {
                sequence: facts.turn_sequence,
                at: &facts.started_at,
                origin: facts.origin_key.as_deref(),
                model: facts.model.as_deref(),
            },
            Start {
                sequence: *turn_sequence,
                at: &start.appended_at,
                origin: origin_key.as_deref(),
                model: model.as_deref(),
            },
        ) {
            return Err(corrupt());
        }
        let owner_row = &rows[source_index(&positions, owner).ok_or_else(corrupt)?];
        let AgentLogKind::OwnerMessage { content } = &owner_row.kind else {
            return Err(corrupt());
        };
        let visible = visibility(
            facts.metadata_sequence,
            facts.end_sequence,
            watermark,
            owner,
            facts.turn_sequence,
        );
        let mut metadata = Default::default();
        if let Some(seq) = facts.metadata_sequence {
            let row = &rows[source_index(&positions, seq).ok_or_else(corrupt)?];
            let AgentLogKind::TurnMetadataSet {
                turn_sequence,
                metadata: value,
            } = &row.kind
            else {
                return Err(corrupt());
            };
            if !header::metadata_matches(facts.turn_sequence, *turn_sequence) {
                return Err(corrupt());
            }
            if visible.metadata {
                metadata = value.clone();
            }
        }
        if let Some(seq) = facts.end_sequence {
            let row = &rows[source_index(&positions, seq).ok_or_else(corrupt)?];
            validate_terminal(facts, row)?;
        }
        let outcome = if visible.active {
            AgentTurnOutcome::Active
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
            messages: if visible.echo_owner {
                vec![AgentTranscriptMessage {
                    sequence: owner_row.seq,
                    role: AgentTranscriptRole::Owner,
                    content: content.clone(),
                    appended_at: owner_row.appended_at.clone(),
                }]
            } else {
                vec![]
            },
            metadata,
            outcome,
        })
    }
}

// formal: core — Match the original terminal event to the stored terminal facts. | Layer 2 event and outcome types | Project the original event and stored outcome with their time, turn, completion and loss evidence into the terminal comparison. | agent_log_segments::transcript_materialize::header::terminal_matches
fn validate_terminal(
    facts: &AgentLogTurnFacts,
    row: &AgentLogEntry,
) -> Result<(), SandboxStoreError> {
    let (observed_turn, observed_ending) = match &row.kind {
        AgentLogKind::TurnCompleted { turn_sequence } => (*turn_sequence, Ending::Completed),
        AgentLogKind::TurnFailed {
            turn_sequence,
            failure,
        } => (
            *turn_sequence,
            Ending::Failed {
                class: &failure.class,
                detail: &failure.detail,
            },
        ),
        AgentLogKind::TurnInterrupted { turn_sequence } => (*turn_sequence, Ending::Interrupted),
        _ => return Err(corrupt()),
    };
    let expected = match &facts.outcome {
        AgentTurnOutcome::Completed { at } => End {
            at,
            ending: Ending::Completed,
        },
        AgentTurnOutcome::Failed { at, failure } => End {
            at,
            ending: Ending::Failed {
                class: &failure.class,
                detail: &failure.detail,
            },
        },
        AgentTurnOutcome::Interrupted { at } => End {
            at,
            ending: Ending::Interrupted,
        },
        AgentTurnOutcome::Active => return Err(corrupt()),
    };
    let observed = End {
        at: &row.appended_at,
        ending: observed_ending,
    };
    if !terminal_matches(
        facts.turn_sequence,
        observed_turn,
        expected,
        observed,
        facts.source_completed,
        facts.lost_frames,
    ) {
        return Err(corrupt());
    }
    Ok(())
}

// formal: core — Admit the exact original message prefix within the encoded byte budget. | JSON serialization and Layer 2 events | Apply the message disposition and serialize the original values. Use the checked encoded total when representable and retain the existing arithmetic fallback before the budget check. | agent_log_segments::transcript_materialize::messages::message_bytes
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
