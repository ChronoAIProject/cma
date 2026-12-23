//! An owner's time-limited permission for Guild to start their shared Agent.
//!
//! Each grant is a new record with a new id, bound to the share exactly as it
//! stood when the owner decided. It only ever moves from active to ended, and
//! nothing in this module starts work.
mod model;
mod service;
mod store;

pub use super::GuildShareError;
pub use crate::ids::GuildLaunchGrantId;
pub use model::{
    GuildLaunchAccess, GuildLaunchEnd, GuildLaunchEndPhase, GuildLaunchEndReason, GuildLaunchGrant,
    GuildLaunchGrantState, GuildLaunchUsage, MAX_GRANT_SECONDS,
};
pub use service::{
    GuildLaunchGrantRequest, GuildLaunchGrantService, GuildLaunchGrantView, GuildLaunchPolicy,
};
#[cfg(any(test, feature = "test-support"))]
pub use store::InMemoryGuildLaunchGrantStore;
pub use store::{GuildLaunchGrantInsert, GuildLaunchGrantStore};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuildLaunchError {
    /// The share itself refused: not the caller's, changed, or unreadable.
    #[error(transparent)]
    Share(#[from] GuildShareError),
    #[error("guild launches are disabled")]
    Disabled,
    #[error("guild launch limits are not configured")]
    LimitsUnconfigured,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("guild share already has an active launch grant")]
    GrantActive,
    #[error("guild launch grant not found")]
    GrantNotFound,
}

impl GuildLaunchError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Share(error) => error.code(),
            Self::Disabled => "guild_launch_disabled",
            Self::LimitsUnconfigured => "guild_launch_limits_unconfigured",
            Self::Invalid(_) => "guild_launch_grant_invalid",
            Self::GrantActive => "guild_launch_grant_active",
            Self::GrantNotFound => "guild_launch_grant_not_found",
        }
    }
}

#[cfg(test)]
mod tests;
