//! An owner's time-limited permission for Guild to start their shared Agent.
//!
//! Each grant is a new record with a new id, bound to the share exactly as it
//! stood when the owner decided. It only ever moves from active to ended.
//! Work starts under it only as a message in the Agent's own command queue,
//! and is counted where that message takes its turn.
mod admission;
mod authorizer;
mod ending;
mod marks;
mod model;
mod outcome;
mod owners;
mod service;
mod start;
mod stop;
mod store;
mod todos;
mod uses;

pub use super::GuildShareError;
pub use crate::ids::{GuildLaunchGrantId, GuildLaunchUseId};
pub use admission::{
    refusal, GuildLaunchAnswer, GuildLaunchReadiness, GuildLaunchService, GuildLaunchStartError,
};
pub use authorizer::GuildLaunchCommandAuthorizer;
#[cfg(any(test, feature = "test-support"))]
pub use ending::InMemoryGuildLaunchEndingStore;
pub use ending::{
    GuildLaunchEnding, GuildLaunchEndingRound, GuildLaunchEndingStore, GuildLaunchScan, ROUND_ROWS,
};
#[cfg(any(test, feature = "test-support"))]
pub use marks::InMemoryGuildLaunchMarkStore;
pub use marks::{GuildLaunchMark, GuildLaunchMarkStore, GuildLaunchStop, GuildLaunchStopReason};
pub use model::{
    GuildLaunchAccess, GuildLaunchEnd, GuildLaunchEndPhase, GuildLaunchEndReason, GuildLaunchGrant,
    GuildLaunchGrantState, GuildLaunchUsage, MAX_GRANT_SECONDS,
};
pub use outcome::{GuildLaunchFinish, GuildLaunchOutcome};
pub use owners::{
    GuildLaunchNoticeRound, GuildLaunchOwnerPass, GuildLaunchOwners, GuildLaunchWithdrawal,
};
pub use service::{
    GuildLaunchGrantRequest, GuildLaunchGrantService, GuildLaunchGrantView, GuildLaunchPolicy,
};
pub use start::{GuildLaunchAdmission, GuildLaunchLimits, GuildLaunchStartRefusal};
#[cfg(any(test, feature = "test-support"))]
pub use store::InMemoryGuildLaunchGrantStore;
pub use store::{GuildLaunchGrantInsert, GuildLaunchGrantStore};
pub use todos::{
    GuildArchiveTodo, GuildArchiveTodoStore, ARCHIVE_TODO_SECONDS, ARCHIVE_TODO_STATE,
};
#[cfg(any(test, feature = "test-support"))]
pub use uses::InMemoryGuildLaunchUseStore;
pub use uses::{
    valid_use_key, GuildLaunchUse, GuildLaunchUseState, GuildLaunchUseStore, MAX_USE_KEY_BYTES,
    REFUSALS_KEPT, REFUSAL_KEPT_SECONDS,
};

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
mod start_tests;
#[cfg(test)]
mod tests;
