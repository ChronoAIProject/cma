//! Owner-declared shares of one continuing Agent with one Guild workspace.
//!
//! The share id is the lasting identity. The Agent behind it can be replaced,
//! and only the share record states that a new Agent continues an earlier one.
mod agents;
pub mod launch;
mod model;
mod service;
mod store;
pub mod work;

pub use crate::ids::GuildShareId;
pub use agents::{AgentFacts, AgentPresence, GuildShareAgents, StoredAgents};
pub use model::{valid_guild_workspace_id, GuildShare, GuildShareState, MAX_AGENT_LINEAGE};
pub use service::{GuildShareResolution, GuildShareService};
pub use store::GuildShareStore;
#[cfg(any(test, feature = "test-support"))]
pub use store::InMemoryGuildShareStore;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuildShareError {
    #[error("guild share management is forbidden")]
    Forbidden,
    #[error("guild shares are disabled")]
    Disabled,
    #[error("account deletion is in progress")]
    AccountDeletionInProgress,
    #[error("guild share not found")]
    NotFound,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("guild share changed since it was read")]
    VersionConflict,
    #[error("guild share is not in the state this change requires")]
    StateConflict,
    #[error("guild share is closed")]
    Closed,
    #[error("agent was replaced in its guild share")]
    AgentSuperseded,
    #[error("agent already belongs to a guild share of this workspace")]
    AgentAlreadyShared,
    #[error("successor has already served this guild share")]
    SuccessorInLineage,
    #[error("guild share cannot record another agent")]
    LineageFull,
    #[error("the previous agent has not finished its work")]
    HandoverPending,
    #[error("guild share dependency is unavailable")]
    Unavailable,
}

impl GuildShareError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Forbidden => "guild_share_forbidden",
            Self::Disabled => "guild_shares_disabled",
            Self::AccountDeletionInProgress => "account_deletion_in_progress",
            Self::NotFound => "guild_share_not_found",
            Self::Invalid(_) => "guild_share_invalid",
            Self::VersionConflict => "guild_share_version_conflict",
            Self::StateConflict => "guild_share_state_conflict",
            Self::Closed => "guild_share_closed",
            Self::AgentSuperseded => "guild_share_agent_superseded",
            Self::AgentAlreadyShared => "guild_share_agent_already_shared",
            Self::SuccessorInLineage => "guild_share_successor_in_lineage",
            Self::LineageFull => "guild_share_lineage_full",
            Self::HandoverPending => "guild_share_handover_pending",
            Self::Unavailable => "guild_share_unavailable",
        }
    }
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
