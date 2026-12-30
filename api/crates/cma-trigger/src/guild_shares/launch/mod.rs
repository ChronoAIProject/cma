//! An owner's time-limited permission for Guild to start their shared Agent.
//!
//! Each grant is a new record with a new id, bound to the share exactly as it
//! stood when the owner decided. It only ever moves from active to ended.
//! Work starts under it only as a message in the Agent's own command queue,
//! and is counted where that message takes its turn.
mod admission;
mod authorizer;
mod ending;
mod outcome;
mod owners;
mod service;
mod stop;
mod todos;

pub use super::GuildShareError;
pub use admission::{
    refusal, GuildLaunchAnswer, GuildLaunchReadiness, GuildLaunchService, GuildLaunchStartError,
};
pub use authorizer::GuildLaunchCommandAuthorizer;
#[cfg(test)]
pub use ending::InMemoryGuildLaunchEndingStore;
pub use ending::{
    GuildLaunchEnding, GuildLaunchEndingRound, GuildLaunchEndingStore, GuildLaunchScan, ROUND_ROWS,
};
pub use outcome::{GuildLaunchFinish, GuildLaunchOutcome};
pub use owners::{
    GuildLaunchNoticeRound, GuildLaunchOwnerPass, GuildLaunchOwners, GuildLaunchWithdrawal,
};
pub use service::{
    GuildLaunchGrantRequest, GuildLaunchGrantService, GuildLaunchGrantView, GuildLaunchPolicy,
};
pub use todos::{
    GuildArchiveTodo, GuildArchiveTodoStore, ARCHIVE_TODO_SECONDS, ARCHIVE_TODO_STATE,
};

use layer2_core::guild_shares::launch::Instant;
pub use layer2_core::guild_shares::launch::{
    valid_use_key, GuildLaunchAccess, GuildLaunchAdmission, GuildLaunchEnd, GuildLaunchEndPhase,
    GuildLaunchEndReason, GuildLaunchError, GuildLaunchGrant, GuildLaunchGrantId,
    GuildLaunchGrantInsert, GuildLaunchGrantState, GuildLaunchGrantStore, GuildLaunchLimits,
    GuildLaunchMark, GuildLaunchMarkStore, GuildLaunchStartRefusal, GuildLaunchStop,
    GuildLaunchStopReason, GuildLaunchUsage, GuildLaunchUse, GuildLaunchUseId, GuildLaunchUseState,
    GuildLaunchUseStore, MAX_GRANT_SECONDS, MAX_USE_KEY_BYTES, REFUSALS_KEPT, REFUSAL_KEPT_SECONDS,
};
#[cfg(test)]
pub use layer2_core::guild_shares::launch::{
    InMemoryGuildLaunchGrantStore, InMemoryGuildLaunchMarkStore, InMemoryGuildLaunchUseStore,
};

#[cfg(test)]
mod tests;
