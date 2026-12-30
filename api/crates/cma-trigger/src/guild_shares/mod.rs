//! Owner-declared shares of one continuing Agent with one Guild workspace.
//!
//! The share id is the lasting identity. The Agent behind it can be replaced,
//! and only the share record states that a new Agent continues an earlier one.
pub mod launch;
mod service;
pub mod work;

pub use service::{GuildShareResolution, GuildShareService};

pub use layer2_core::guild_shares::{
    valid_guild_workspace_id, AgentFacts, AgentPresence, GuildShare, GuildShareAgents,
    GuildShareError, GuildShareId, GuildShareState, GuildShareStore, StoredAgents,
    MAX_AGENT_LINEAGE,
};

#[cfg(test)]
pub use layer2_core::guild_shares::InMemoryGuildShareStore;

#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
