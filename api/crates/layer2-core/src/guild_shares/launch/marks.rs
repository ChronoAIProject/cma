//! What is noted against a use while it holds its share: since when its
//! turn has waited for an approval, and that it is to be stopped although
//! its grant still stands. A use has at most one mark, under its own id.
//! Ending a grant needs none: the grant's own record says that.
use super::{GuildLaunchUse, GuildLaunchUseId, GuildShareError};
use crate::SubjectId;
use serde::{Deserialize, Serialize};

/// Why a use is to be stopped while its grant is in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildLaunchStopReason {
    /// Guild took the work back.
    Withdrawn,
    /// Guild could not be told in time that the work is still held.
    Unreachable,
    /// The turn waited for one approval longer than a launch may.
    ApprovalOverdue,
    /// The command did not get to begin its turn. It is refused while it
    /// waits; a turn that did begin is left to run.
    Unstarted,
}

impl GuildLaunchStopReason {
    pub const ALL: [Self; 4] = [
        Self::Withdrawn,
        Self::Unreachable,
        Self::ApprovalOverdue,
        Self::Unstarted,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Withdrawn => "withdrawn",
            Self::Unreachable => "unreachable",
            Self::ApprovalOverdue => "approval_overdue",
            Self::Unstarted => "unstarted",
        }
    }

    /// Whether a turn that has begun is interrupted for this reason.
    pub const fn interrupts(self) -> bool {
        !matches!(self, Self::Unstarted)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuildLaunchStop {
    pub reason: GuildLaunchStopReason,
    /// The store's clock when the stop was recorded.
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildLaunchMark {
    pub use_id: GuildLaunchUseId,
    pub owner: SubjectId,
    /// Since when the turn has waited for an approval, on the store's clock.
    /// Absent while it waits for none.
    pub waiting_since: Option<String>,
    pub stop: Option<GuildLaunchStop>,
}

impl GuildLaunchMark {
    /// The stop that reaches a turn which has begun, if one is recorded.
    pub fn interrupting(&self) -> Option<&GuildLaunchStop> {
        self.stop.as_ref().filter(|stop| stop.reason.interrupts())
    }

    /// Whether a stop for `reason` may be recorded over what stands. The
    /// first stop recorded stands, except that one which leaves a begun
    /// turn alone gives way to one that interrupts it.
    pub fn takes(&self, reason: GuildLaunchStopReason) -> bool {
        match &self.stop {
            None => true,
            Some(stop) => !stop.reason.interrupts() && reason.interrupts(),
        }
    }
}

/// Failures are `GuildShareError::Unavailable`: the answer is unknown and
/// nothing may be assumed from it. Every stamp is the store's own clock at
/// the moment of the write, the clock that also stamps the end of a grant.
#[async_trait::async_trait]
pub trait GuildLaunchMarkStore: Send + Sync {
    async fn get(&self, id: &GuildLaunchUseId) -> Result<Option<GuildLaunchMark>, GuildShareError>;
    /// Records that `of` is to be stopped, unless a stop that stands is
    /// recorded already, and returns the mark as it stands afterwards.
    async fn stop(
        &self,
        of: &GuildLaunchUse,
        reason: GuildLaunchStopReason,
    ) -> Result<GuildLaunchMark, GuildShareError>;
    /// Starts the approval wait of `of`, unless one is running.
    async fn wait(&self, of: &GuildLaunchUse) -> Result<(), GuildShareError>;
    /// Ends the wait that began at `since`, if it is still that wait.
    async fn resume(&self, id: &GuildLaunchUseId, since: &str) -> Result<(), GuildShareError>;
    /// Records the stop for an overdue approval if the wait that began at
    /// `since` is still running and no stop interrupts the turn already.
    /// `false` when it is not: the approval was answered first, or the turn
    /// is being stopped for another reason.
    async fn overdue(&self, id: &GuildLaunchUseId, since: &str) -> Result<bool, GuildShareError>;
    /// Removes `stop` if it is still the stop recorded.
    async fn lift(
        &self,
        id: &GuildLaunchUseId,
        stop: &GuildLaunchStop,
    ) -> Result<(), GuildShareError>;
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::InMemoryGuildLaunchMarkStore;

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::*;
    use crate::guild_shares::launch::{GuildLaunchGrantStore, InMemoryGuildLaunchGrantStore};
    use std::sync::{Arc, Mutex};

    /// Marks stamped with the in-memory grant store's clock, which tests set.
    pub struct InMemoryGuildLaunchMarkStore {
        clock: Arc<InMemoryGuildLaunchGrantStore>,
        rows: Mutex<Vec<GuildLaunchMark>>,
    }

    impl InMemoryGuildLaunchMarkStore {
        pub fn over(clock: Arc<InMemoryGuildLaunchGrantStore>) -> Self {
            Self {
                clock,
                rows: Mutex::default(),
            }
        }

        /// Every mark as it stands.
        pub fn rows(&self) -> Vec<GuildLaunchMark> {
            self.rows.lock().unwrap().clone()
        }

        /// What the transaction that takes an approval's answer does: it
        /// takes none once a stop interrupts the turn, and it ends the wait.
        pub fn answered(&self, id: &GuildLaunchUseId) -> bool {
            let mut rows = self.rows.lock().unwrap();
            let Some(row) = rows.iter_mut().find(|row| &row.use_id == id) else {
                return true;
            };
            if row.interrupting().is_some() {
                return false;
            }
            row.waiting_since = None;
            true
        }

        /// Changes the mark of `of`, creating it first if it has none.
        async fn amend(
            &self,
            of: &GuildLaunchUse,
            change: impl FnOnce(&mut GuildLaunchMark, String),
        ) -> Result<GuildLaunchMark, GuildShareError> {
            let now = self.clock.now().await?;
            let mut rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            let at = match rows.iter().position(|row| row.use_id == of.use_id) {
                Some(at) => at,
                None => {
                    rows.push(GuildLaunchMark {
                        use_id: of.use_id.clone(),
                        owner: of.owner.clone(),
                        waiting_since: None,
                        stop: None,
                    });
                    rows.len() - 1
                }
            };
            change(&mut rows[at], now);
            Ok(rows[at].clone())
        }
    }

    #[async_trait::async_trait]
    impl GuildLaunchMarkStore for InMemoryGuildLaunchMarkStore {
        async fn get(
            &self,
            id: &GuildLaunchUseId,
        ) -> Result<Option<GuildLaunchMark>, GuildShareError> {
            let rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            Ok(rows.iter().find(|row| &row.use_id == id).cloned())
        }

        async fn stop(
            &self,
            of: &GuildLaunchUse,
            reason: GuildLaunchStopReason,
        ) -> Result<GuildLaunchMark, GuildShareError> {
            self.amend(of, |row, at| {
                if row.takes(reason) {
                    row.stop = Some(GuildLaunchStop { reason, at });
                }
            })
            .await
        }

        async fn wait(&self, of: &GuildLaunchUse) -> Result<(), GuildShareError> {
            self.amend(of, |row, at| {
                row.waiting_since.get_or_insert(at);
            })
            .await
            .map(drop)
        }

        async fn resume(&self, id: &GuildLaunchUseId, since: &str) -> Result<(), GuildShareError> {
            let mut rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            if let Some(row) = rows.iter_mut().find(|row| &row.use_id == id) {
                if row.waiting_since.as_deref() == Some(since) {
                    row.waiting_since = None;
                }
            }
            Ok(())
        }

        async fn overdue(
            &self,
            id: &GuildLaunchUseId,
            since: &str,
        ) -> Result<bool, GuildShareError> {
            let at = self.clock.now().await?;
            let mut rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            let Some(row) = rows.iter_mut().find(|row| &row.use_id == id) else {
                return Ok(false);
            };
            let reason = GuildLaunchStopReason::ApprovalOverdue;
            if row.waiting_since.as_deref() != Some(since) || !row.takes(reason) {
                return Ok(false);
            }
            row.stop = Some(GuildLaunchStop { reason, at });
            Ok(true)
        }

        async fn lift(
            &self,
            id: &GuildLaunchUseId,
            stop: &GuildLaunchStop,
        ) -> Result<(), GuildShareError> {
            let mut rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            if let Some(row) = rows.iter_mut().find(|row| &row.use_id == id) {
                if row.stop.as_ref() == Some(stop) {
                    row.stop = None;
                }
            }
            Ok(())
        }
    }
}
