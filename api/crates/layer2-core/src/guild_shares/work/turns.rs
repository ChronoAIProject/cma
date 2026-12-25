//! What a finished turn left in its Agent's own record: its last words
//! and what it used. Read for the one turn that is named, and for nothing
//! else of the conversation.
use super::runs::GuildTokens;
use crate::{
    guild_shares::GuildShareError,
    sandbox::{
        store::{AgentLogStore, AgentResponseLogStore, AgentStore, SandboxStoreError},
        AgentLogTurnFacts,
    },
    AgentId,
};
use async_trait::async_trait;
use std::{fmt, sync::Arc};

#[derive(Clone, PartialEq, Eq)]
pub enum GuildTurnAnswer {
    /// The turn finished by itself and these were its last words.
    Whole(String),
    /// The turn left no last words that can be read whole: it did not
    /// finish by itself, said nothing at its end, or part of what it said
    /// was lost.
    Broken,
    /// The record is kept in a form whose words are not read here.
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
            Ok(None) => {
                let answer = GuildTurnAnswer::Unread;
                return Ok(GuildTurnLeft {
                    answer,
                    tokens: None,
                });
            }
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
