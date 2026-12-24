//! What CMA owes Guild once a launch grant has ended: one notice that the
//! share's registration there is to be archived. A notice names no owner and
//! no Agent, so it may outlive the owner's records, and it is deleted on its
//! own deadline whether or not anything ever delivered it. Nothing delivers
//! it yet.
use super::{GuildLaunchGrant, GuildLaunchGrantId};
use crate::guild_shares::GuildShareId;
use std::time::{Duration, UNIX_EPOCH};

/// A notice is kept at most thirty days from the moment it is owed.
pub const ARCHIVE_TODO_SECONDS: u64 = 30 * 86_400;
/// The one thing a notice asks of Guild so far.
pub const ARCHIVE_TODO_STATE: &str = "archived";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildArchiveTodo {
    /// One notice for each grant, however often it is recorded.
    pub grant_id: GuildLaunchGrantId,
    pub share_id: GuildShareId,
    pub guild_workspace_id: String,
    pub owed_at: String,
    pub expires_at: String,
}

impl GuildArchiveTodo {
    /// The notice `grant` leaves, owed from `now` on the store's clock.
    pub fn owed(grant: &GuildLaunchGrant, now: &str) -> Option<Self> {
        let owed = crate::seconds_from_rfc3339(now)?;
        Some(Self {
            grant_id: grant.grant_id.clone(),
            share_id: grant.share_id.clone(),
            guild_workspace_id: grant.guild_workspace_id.clone(),
            owed_at: now.to_owned(),
            expires_at: crate::rfc3339_at(
                UNIX_EPOCH + Duration::from_secs(owed + ARCHIVE_TODO_SECONDS),
            ),
        })
    }
}
