use super::GuildShareError;
use crate::{ids::GuildShareId, AgentId, SubjectId};
use serde::{Deserialize, Serialize};

pub const MAX_AGENT_LINEAGE: usize = 256;
const MAX_ID_BYTES: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildShareState {
    Active,
    Cancelled,
    /// Terminal. The share id is retired and never serves another Agent.
    Closed,
}

impl GuildShareState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Cancelled => "cancelled",
            Self::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuildShare {
    pub share_id: GuildShareId,
    pub owner: SubjectId,
    pub guild_workspace_id: String,
    pub current_agent_id: AgentId,
    /// Every Agent that has served this share, oldest first. The last is current.
    pub agent_lineage: Vec<AgentId>,
    pub state: GuildShareState,
    /// Advances on every committed change. Authority pinned to an older value is void.
    pub mapping_version: u64,
    pub created_at: String,
    pub updated_at: String,
}

/// Guild assigns workspace ids. Only their shape is checked here.
pub fn valid_guild_workspace_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_ID_BYTES && value.bytes().all(|b| b.is_ascii_graphic())
}

impl GuildShare {
    pub(super) fn new(
        owner: SubjectId,
        guild_workspace_id: String,
        agent: AgentId,
        now: String,
    ) -> Self {
        Self {
            share_id: GuildShareId::generate(),
            owner,
            guild_workspace_id,
            current_agent_id: agent.clone(),
            agent_lineage: vec![agent],
            state: GuildShareState::Active,
            mapping_version: 1,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    /// The Agent the current one replaced, if any.
    pub fn previous_agent_id(&self) -> Option<&AgentId> {
        self.agent_lineage.iter().rev().nth(1)
    }

    pub fn validate(&self) -> Result<(), GuildShareError> {
        let lineage = &self.agent_lineage;
        let distinct = lineage
            .iter()
            .enumerate()
            .all(|(index, agent)| !lineage[..index].contains(agent));
        if !crate::document_artifacts::valid_id(self.share_id.as_str(), "gsh_")
            || self.owner.as_str().is_empty()
            || !valid_guild_workspace_id(&self.guild_workspace_id)
            || lineage.is_empty()
            || lineage.len() > MAX_AGENT_LINEAGE
            || lineage
                .iter()
                .any(|agent| agent.as_str().is_empty() || agent.as_str().len() > MAX_ID_BYTES)
            || !distinct
            || lineage.last() != Some(&self.current_agent_id)
            || self.mapping_version == 0
            || crate::seconds_from_rfc3339(&self.created_at).is_none()
            || crate::seconds_from_rfc3339(&self.updated_at).is_none()
        {
            return Err(GuildShareError::Invalid("invalid guild share"));
        }
        Ok(())
    }

    fn advanced(&self, state: GuildShareState, now: String) -> Result<Self, GuildShareError> {
        let mut next = self.clone();
        next.state = state;
        next.mapping_version = self
            .mapping_version
            .checked_add(1)
            .ok_or(GuildShareError::Unavailable)?;
        next.updated_at = now;
        Ok(next)
    }

    pub(super) fn cancelled(&self, now: String) -> Result<Self, GuildShareError> {
        self.advanced(GuildShareState::Cancelled, now)
    }

    pub(super) fn restored(&self, now: String) -> Result<Self, GuildShareError> {
        self.advanced(GuildShareState::Active, now)
    }

    pub(super) fn closed(&self, now: String) -> Result<Self, GuildShareError> {
        self.advanced(GuildShareState::Closed, now)
    }

    pub(super) fn replaced(
        &self,
        successor: &AgentId,
        now: String,
    ) -> Result<Self, GuildShareError> {
        if self.agent_lineage.contains(successor) {
            return Err(GuildShareError::SuccessorInLineage);
        }
        if self.agent_lineage.len() >= MAX_AGENT_LINEAGE {
            return Err(GuildShareError::LineageFull);
        }
        let mut next = self.advanced(GuildShareState::Active, now)?;
        next.current_agent_id = successor.clone();
        next.agent_lineage.push(successor.clone());
        Ok(next)
    }
}
