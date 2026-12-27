//! The shares listed in each workspace, as work is matched to them, and
//! what is noted on a share's record when something happens to its work
//! or to its workspace. The record is the one the rounds that keep the
//! workspace told work from, so what is noted here changes what the
//! workspace is told next.
use super::registration::GuildRegistrationStore;
use crate::guild_shares::{GuildShareError, GuildShareId};
use async_trait::async_trait;

/// How often a workspace is asked what work it has open for this
/// service's Agents. An offer that never arrived is found then.
pub const SWEEP_SECONDS: u64 = 1800;
/// How long one look at a workspace's open work keeps others from
/// looking, and how soon a look that failed is made again.
pub const SWEEP_CLAIM_SECONDS: u64 = 300;
/// How long a share takes no work after work it could not start. Twice
/// as long each time in a row, and never longer than an hour.
pub const COOL_SECONDS: u64 = 300;
pub const LONGEST_COOL_SECONDS: u64 = 3600;

/// The wait after the `step`th time in a row, counted from nought.
pub const fn cool_seconds(step: u32) -> u64 {
    let step = if step > 8 { 8 } else { step };
    let wait = COOL_SECONDS << step;
    if wait > LONGEST_COOL_SECONDS {
        LONGEST_COOL_SECONDS
    } else {
        wait
    }
}

/// A share a workspace was last told takes work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildListed {
    pub share_id: GuildShareId,
    /// The workspace's own id for the listed Agent.
    pub agent_ref: String,
    /// It waits after work it could not start, and takes none meanwhile.
    pub cooling: bool,
}

/// Failures are `GuildShareError::Unavailable`: nothing may be assumed.
#[async_trait]
pub trait GuildRoster: GuildRegistrationStore {
    /// The shares the workspace has an id for and was last told take
    /// work.
    async fn listed(&self, guild_workspace_id: &str) -> Result<Vec<GuildListed>, GuildShareError>;
    /// A workspace that confirmed a share as taking work and whose open
    /// work is due to be looked for: the one due longest. Nobody else is
    /// given it for `SWEEP_CLAIM_SECONDS`.
    async fn sweep(&self) -> Result<Option<String>, GuildShareError>;
    /// The workspace's open work was looked for. It is due to be looked
    /// for again `SWEEP_SECONDS` from now.
    async fn swept(&self, guild_workspace_id: &str) -> Result<(), GuildShareError>;
    /// Has the workspace's open work looked for now: a share of it can
    /// take work that it could not a moment ago.
    async fn look(&self, guild_workspace_id: &str) -> Result<(), GuildShareError>;
    /// Something changed for the whole workspace. Every record of it is
    /// due now, whatever it waited for, and whoever is working on one
    /// writes nothing more. `reconnected` notes on each that the
    /// workspace's connection to this service changed.
    async fn recheck(
        &self,
        guild_workspace_id: &str,
        reconnected: bool,
    ) -> Result<(), GuildShareError>;
    /// The workspace said that the Agent it knows as `agent_ref` changed.
    /// The share's record counts it and is due now.
    async fn question(
        &self,
        guild_workspace_id: &str,
        agent_ref: &str,
    ) -> Result<(), GuildShareError>;
    /// The share could not start the work the workspace gave as `run_id`.
    /// It takes none for a while, longer each time in a row. The same
    /// work is counted once. The record is due now, and whoever is
    /// working on it writes nothing more.
    async fn cool(&self, share: &GuildShareId, run_id: &str) -> Result<(), GuildShareError>;
    /// The share started work. The next wait is the shortest again.
    async fn warmed(&self, share: &GuildShareId) -> Result<(), GuildShareError>;
}

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::*;
    use crate::guild_shares::work::{
        listing::GuildAvailability,
        registration::{memory::Row, GuildTold, InMemoryGuildRegistrationStore},
    };

    /// Whether the workspace was last told that the share takes work.
    fn open(row: &Row) -> bool {
        let active = GuildTold::Listed {
            availability: GuildAvailability::Active,
        };
        row.record.told == Some(active)
    }

    /// The claim on the record ends, and it is due now.
    fn due(row: &mut Row, now: u64) {
        row.due_at = now;
        row.claimed_until = now;
        row.record.claim += 1;
    }

    #[async_trait]
    impl GuildRoster for InMemoryGuildRegistrationStore {
        async fn listed(
            &self,
            guild_workspace_id: &str,
        ) -> Result<Vec<GuildListed>, GuildShareError> {
            let (rows, now) = self.open()?;
            let here = rows
                .values()
                .filter(|row| row.record.guild_workspace_id == guild_workspace_id && open(row));
            let listed = here.filter_map(|row| {
                Some(GuildListed {
                    share_id: row.record.share_id.clone(),
                    agent_ref: row.record.agent_ref.clone()?,
                    cooling: row.cool_until > now,
                })
            });
            Ok(listed.collect())
        }

        async fn sweep(&self) -> Result<Option<String>, GuildShareError> {
            let (mut rows, now) = self.open()?;
            let due = |row: &&Row| {
                open(row)
                    && row.record.confirmed
                    && row.record.agent_ref.is_some()
                    && row.sweep_due <= now
            };
            let Some(workspace) = rows
                .values()
                .filter(due)
                .min_by_key(|row| row.sweep_due)
                .map(|row| row.record.guild_workspace_id.clone())
            else {
                return Ok(None);
            };
            for row in rows.values_mut() {
                if row.record.guild_workspace_id == workspace {
                    row.sweep_due = now + SWEEP_CLAIM_SECONDS;
                }
            }
            Ok(Some(workspace))
        }

        async fn swept(&self, guild_workspace_id: &str) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.open()?;
            for row in rows.values_mut() {
                if row.record.guild_workspace_id == guild_workspace_id {
                    row.sweep_due = now + SWEEP_SECONDS;
                }
            }
            Ok(())
        }

        async fn look(&self, guild_workspace_id: &str) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.open()?;
            for row in rows.values_mut() {
                if row.record.guild_workspace_id == guild_workspace_id {
                    row.sweep_due = now;
                }
            }
            Ok(())
        }

        async fn recheck(
            &self,
            guild_workspace_id: &str,
            reconnected: bool,
        ) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.open()?;
            for row in rows.values_mut() {
                if row.record.guild_workspace_id == guild_workspace_id {
                    due(row, now);
                    row.sweep_due = now;
                    row.record.reconnected |= reconnected;
                }
            }
            Ok(())
        }

        async fn question(
            &self,
            guild_workspace_id: &str,
            agent_ref: &str,
        ) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.open()?;
            for row in rows.values_mut() {
                if row.record.guild_workspace_id == guild_workspace_id
                    && row.record.agent_ref.as_deref() == Some(agent_ref)
                {
                    row.record.hints += 1;
                    row.due_at = row.due_at.min(now);
                }
            }
            Ok(())
        }

        async fn cool(&self, share: &GuildShareId, run_id: &str) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.open()?;
            let Some(row) = rows.get_mut(share.as_str()) else {
                return Ok(());
            };
            if row.cooled_for.as_deref() == Some(run_id) {
                return Ok(());
            }
            row.cool_until = now + cool_seconds(row.cool_step);
            row.cool_step = row.cool_step.saturating_add(1);
            row.cooled_for = Some(run_id.to_owned());
            due(row, now);
            Ok(())
        }

        async fn warmed(&self, share: &GuildShareId) -> Result<(), GuildShareError> {
            let (mut rows, _) = self.open()?;
            if let Some(row) = rows.get_mut(share.as_str()) {
                row.cool_step = 0;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "roster_tests.rs"]
mod tests;
