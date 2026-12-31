//! Materialize one turn from certified original header evidence. Stores prove
//! that these are all header events in the captured turn before calling this.
use super::agent_reads_fold::{transcript_message, TranscriptFold};
use super::{Agent, AgentLogEntry, AgentLogKind, AgentLogProjectionState, AgentTranscriptTurn};
use cma_conversation_domain::log_projection::{
    valid_metadata_count, valid_metadata_pair, valid_retained_model,
};
use cma_conversation_domain::transcript_rows::{
    inside_transcript_window, transcript_window_end, valid_open_window, valid_transcript_row,
    valid_window_owner,
};

pub struct AgentTranscriptWindow {
    pub start: AgentLogEntry,
    pub owner: AgentLogEntry,
    pub metadata: Option<AgentLogEntry>,
    pub terminal: Option<AgentLogEntry>,
    pub gaps: Vec<AgentLogEntry>,
}

impl AgentTranscriptWindow {
    pub fn header(&self, agent: &Agent) -> Result<AgentTranscriptTurn, String> {
        self.header_at(agent, agent.conversation.last_seq)
    }

    pub fn header_at(&self, agent: &Agent, through: u64) -> Result<AgentTranscriptTurn, String> {
        if through > agent.conversation.last_seq {
            return Err("transcript window exceeds its verified source".into());
        }
        let AgentLogKind::TurnStarted {
            turn_sequence,
            origin_key,
            model,
        } = &self.start.kind
        else {
            return Err("transcript window has no turn start".into());
        };
        let turn = *turn_sequence;
        if turn != self.start.seq || !valid_retained_model(model.as_deref()) {
            return Err("transcript window has an invalid turn start".into());
        }
        for row in std::iter::once(&self.start)
            .chain(std::iter::once(&self.owner))
            .chain(self.metadata.iter())
            .chain(self.terminal.iter())
            .chain(&self.gaps)
        {
            if !valid_transcript_row(
                row.agent_id == agent.id,
                crate::seconds_from_rfc3339(&row.appended_at).is_some(),
                0,
                row.seq,
                Some(through),
            ) {
                return Err("transcript window source identity is invalid".into());
            }
        }
        if !matches!(self.owner.kind, AgentLogKind::OwnerMessage { .. }) {
            return Err("transcript window owner evidence is invalid".into());
        }
        let queued = AgentLogProjectionState::queued_owner(&self.start);
        if !valid_window_owner(turn, self.owner.seq, queued) {
            return Err("transcript window owner sequence is invalid".into());
        }
        let mut fold = TranscriptFold::default();
        if queued.is_some() {
            fold.owner_message(transcript_message(&self.owner), false)?;
        }
        fold.start(turn, origin_key.clone(), &self.start.appended_at)?;
        if queued.is_none() {
            fold.owner_message(transcript_message(&self.owner), false)?;
        }
        let terminal = self.terminal.as_ref().map(|row| row.seq);
        let Some(end) = transcript_window_end(turn, self.owner.seq, terminal, through) else {
            return Err("transcript window terminal sequence is invalid".into());
        };
        if let Some(row) = &self.metadata {
            let AgentLogKind::TurnMetadataSet {
                turn_sequence,
                metadata,
            } = &row.kind
            else {
                return Err("transcript window metadata evidence is invalid".into());
            };
            if *turn_sequence != turn
                || !inside_transcript_window(turn, row.seq, end)
                || !valid_metadata_count(metadata.len())
                || !metadata.iter().all(|(k, v)| valid_metadata_pair(k, v))
            {
                return Err("transcript window metadata is invalid".into());
            }
            fold.active.as_mut().unwrap().metadata = Some(metadata.clone());
        }
        let mut previous = turn;
        for row in &self.gaps {
            let AgentLogKind::ConversationGap { frames } = row.kind else {
                return Err("transcript window gap evidence is invalid".into());
            };
            if !inside_transcript_window(previous, row.seq, end) || frames == 0 {
                return Err("transcript window gap sequence is invalid".into());
            }
            previous = row.seq;
            fold.gap(frames)?;
        }
        if let Some(row) = &self.terminal {
            use super::AgentTurnOutcome;
            let (sequence, outcome) = match &row.kind {
                AgentLogKind::TurnCompleted { turn_sequence } => (
                    *turn_sequence,
                    AgentTurnOutcome::Completed {
                        at: row.appended_at.clone(),
                    },
                ),
                AgentLogKind::TurnFailed {
                    turn_sequence,
                    failure,
                } => (
                    *turn_sequence,
                    AgentTurnOutcome::Failed {
                        at: row.appended_at.clone(),
                        failure: failure.clone(),
                    },
                ),
                AgentLogKind::TurnInterrupted { turn_sequence } => (
                    *turn_sequence,
                    AgentTurnOutcome::Interrupted {
                        at: row.appended_at.clone(),
                    },
                ),
                _ => return Err("transcript window terminal evidence is invalid".into()),
            };
            if sequence != turn {
                return Err("transcript window terminal belongs to another turn".into());
            }
            fold.finish(turn, outcome)?;
        } else {
            if !valid_open_window(
                turn,
                through,
                agent.conversation.last_seq,
                agent.conversation.active_turn,
            ) {
                return Err("transcript window active turn disagrees with Agent".into());
            }
            fold.finish_active()?;
        }
        let mut result = fold.turns.pop().ok_or("transcript window is incomplete")?;
        // The header repeats owner text; the source page decides which message
        // rows are included. A queued owner belongs only to the first window.
        result.messages.retain(|message| message.sequence < turn);
        Ok(result)
    }
}
