//! What a finished turn left in its Agent's own record: its last words
//! and what it used. Read for the one turn that is named, and for nothing
//! else of the conversation.
use super::{
    runs::GuildTokens,
    turns_rows::{TurnRows, MAX_BYTES, MAX_ROWS},
};
use crate::guild_shares::GuildShareError;
use async_trait::async_trait;
use layer2_core::{
    sandbox::{
        store::{
            AgentLogStore, AgentResponseLogStore, AgentStore, SandboxStoreError, MAX_PAGE_SIZE,
        },
        Agent, AgentLogEntry, AgentLogKind, AgentLogTurnFacts,
    },
    AgentId,
};
use std::{fmt, sync::Arc};

#[derive(Clone, PartialEq, Eq)]
pub enum GuildTurnAnswer {
    /// The turn finished by itself and these were its last words.
    Whole(String),
    /// The turn left no last words that can be read whole: it did not
    /// finish by itself, said nothing at its end, or part of what it said
    /// was lost.
    Broken,
    /// The turn's words are not read here: it is too long to be read
    /// through, or its record cannot say which of them were its last.
    Unread,
}

/// An answer is the Agent's own text and is not shown here.
impl fmt::Debug for GuildTurnAnswer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Whole(_) => "Whole",
            Self::Broken => "Broken",
            Self::Unread => "Unread",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildTurnLeft {
    pub answer: GuildTurnAnswer,
    /// What the turn used. `None` while its Agent's record does not say.
    pub tokens: Option<GuildTokens>,
}

/// Failures are `GuildShareError::Unavailable`: the record could not be
/// read now, and nothing may be assumed from that.
#[async_trait]
pub trait GuildTurns: Send + Sync {
    async fn active(
        &self,
        caller: &super::GuildQuestionCaller,
    ) -> Result<Option<u64>, GuildShareError>;
    async fn left(&self, agent: &AgentId, turn: u64) -> Result<GuildTurnLeft, GuildShareError>;
}

/// What the turn used, as its record counts it at the turn's end.
fn tokens(facts: &AgentLogTurnFacts) -> Option<GuildTokens> {
    facts.response_usage.map(|used| GuildTokens {
        input: used.input_tokens,
        output: used.output_tokens,
    })
}

/// The turns in the stored Agent records.
pub struct StoredTurns<A: ?Sized, L: ?Sized> {
    pub agents: Arc<A>,
    pub logs: Arc<L>,
}

#[async_trait]
impl<A, L> GuildTurns for StoredTurns<A, L>
where
    A: AgentStore + ?Sized,
    L: AgentResponseLogStore + AgentLogStore + ?Sized,
{
    async fn active(
        &self,
        caller: &super::GuildQuestionCaller,
    ) -> Result<Option<u64>, GuildShareError> {
        let agent = self
            .agents
            .get_agent(&caller.agent_id)
            .await
            .map_err(|_| GuildShareError::Unavailable)?;
        Ok(agent
            .filter(|a| {
                a.id == caller.agent_id
                    && a.owner == caller.owner
                    && a.sandbox_id == caller.sandbox_id
                    && a.conversation.conversation_id.as_deref() == Some(&caller.conversation)
            })
            .and_then(|a| a.conversation.active_turn))
    }

    async fn left(&self, agent: &AgentId, turn: u64) -> Result<GuildTurnLeft, GuildShareError> {
        let unavailable = |_: SandboxStoreError| GuildShareError::Unavailable;
        let gone = GuildTurnLeft {
            answer: GuildTurnAnswer::Broken,
            tokens: None,
        };
        let Some(agent) = self.agents.get_agent(agent).await.map_err(unavailable)? else {
            // Nothing is left of an Agent that is gone.
            return Ok(gone);
        };
        let facts = match self.logs.agent_output_reader(&agent, Some(turn)).await {
            Ok(Some(reader)) => reader
                .metadata()
                .turn
                .as_ref()
                .map(|turn| turn.facts.clone()),
            // The record keeps no index of its turns.
            Ok(None) => return self.rows(&agent, turn).await,
            Err(SandboxStoreError::NotFound | SandboxStoreError::Corrupt(_)) => return Ok(gone),
            Err(error) => return Err(unavailable(error)),
        };
        let Some(facts) = facts.filter(|facts| facts.turn_sequence == turn) else {
            return Ok(gone);
        };
        let tokens = tokens(&facts);
        let answer = match facts.final_answer_sequence() {
            None => GuildTurnAnswer::Broken,
            Some(sequence) => match self.logs.agent_log_final_answer(&agent, sequence).await {
                Ok(Some(found)) if found.turn_sequence == turn => {
                    GuildTurnAnswer::Whole(found.message.content)
                }
                Ok(Some(_)) => GuildTurnAnswer::Broken,
                Ok(None) => GuildTurnAnswer::Unread,
                Err(SandboxStoreError::NotFound | SandboxStoreError::Corrupt(_)) => {
                    GuildTurnAnswer::Broken
                }
                Err(error) => return Err(unavailable(error)),
            },
        };
        Ok(GuildTurnLeft { answer, tokens })
    }
}

impl<A, L> StoredTurns<A, L>
where
    A: AgentStore + ?Sized,
    L: AgentResponseLogStore + AgentLogStore + ?Sized,
{
    /// What the turn left in a record that keeps no index of its turns.
    /// The rows are read from the turn's first to the next turn's first,
    /// and no others: nothing else of the conversation is looked at. A
    /// turn with more rows than are read here, or heavier ones, is not
    /// told.
    async fn rows(&self, agent: &Agent, turn: u64) -> Result<GuildTurnLeft, GuildShareError> {
        let gone = || GuildTurnLeft {
            answer: GuildTurnAnswer::Broken,
            tokens: None,
        };
        // A record with rows missing, or rows that are not its own, says
        // nothing that can be told. One that cannot be read now may later.
        let read = |error: SandboxStoreError| match error {
            SandboxStoreError::NotFound
            | SandboxStoreError::Corrupt(_)
            | SandboxStoreError::SequenceConflict => None,
            _ => Some(GuildShareError::Unavailable),
        };
        let last = agent.conversation.last_seq;
        if turn == 0 || turn > last {
            return Ok(gone());
        }
        let first = match self.logs.agent_log_entry(&agent.id, turn).await {
            Ok(first) => first.filter(|row| row.seq == turn && row.agent_id == agent.id),
            Err(error) => return read(error).map_or_else(|| Ok(gone()), Err),
        };
        let weight = |row: &AgentLogEntry| {
            let written = serde_json::to_vec(row);
            written.map_or(usize::MAX, |written| written.len())
        };
        let begins = |row: &AgentLogEntry| {
            matches!(row.kind, AgentLogKind::TurnStarted { turn_sequence, .. }
                if turn_sequence == turn)
        };
        let Some(mut bytes) = first
            .filter(begins)
            .and_then(|row| MAX_BYTES.checked_sub(weight(&row)))
        else {
            return Ok(gone());
        };
        let through = last.min(turn.saturating_add(MAX_ROWS - 1));
        let (mut rows, mut after) = (TurnRows::of(turn), turn);
        while after < through {
            let page = (through - after).min(u64::from(MAX_PAGE_SIZE)) as u16;
            let asked = self.logs.agent_log_answer_range(agent, after, page, bytes);
            let page = match asked.await {
                Ok(Some(page)) => page,
                Ok(None) => return Ok(rows.left(true)),
                Err(error) => return read(error).map_or_else(|| Ok(gone()), Err),
            };
            if page.is_empty() {
                return Ok(gone());
            }
            for row in page {
                after += 1;
                if row.seq != after || row.agent_id != agent.id {
                    return Ok(gone());
                }
                let Some(left) = bytes.checked_sub(weight(&row)) else {
                    return Ok(rows.left(true));
                };
                bytes = left;
                if !rows.take(row.kind) {
                    return Ok(rows.left(false));
                }
            }
        }
        Ok(rows.left(through < last))
    }
}
