use super::{GuildLaunchEndReason, GuildLaunchGrant, GuildLaunchGrantId, GuildShareError};
use crate::{guild_shares::GuildShareId, SubjectId};

/// What became of an attempt to record a new grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildLaunchGrantInsert {
    Inserted,
    /// The request key already created a grant of this share.
    KeyUsed,
    /// The share already has an active grant.
    ActiveExists,
}

/// Failures are `GuildShareError::Unavailable`: the answer is unknown and
/// nothing may be assumed from it.
#[async_trait::async_trait]
pub trait GuildLaunchGrantStore: Send + Sync {
    /// The store's own clock in the model's time format. It alone decides
    /// expiry and the UTC day, so replicas with different clocks agree.
    async fn now(&self) -> Result<String, GuildShareError>;
    /// A share holds one active grant at a time, and a request key creates
    /// one grant of a share. A write that would break either changes nothing.
    async fn insert(
        &self,
        grant: &GuildLaunchGrant,
    ) -> Result<GuildLaunchGrantInsert, GuildShareError>;
    async fn get(
        &self,
        id: &GuildLaunchGrantId,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError>;
    async fn for_key(
        &self,
        share: &GuildShareId,
        key_sha256: &str,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError>;
    async fn active(
        &self,
        share: &GuildShareId,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError>;
    /// Newest first, and by id among grants given in the same second.
    /// `after` is the last grant of the previous page.
    async fn list(
        &self,
        share: &GuildShareId,
        after: Option<&GuildLaunchGrant>,
        limit: usize,
    ) -> Result<Vec<GuildLaunchGrant>, GuildShareError>;
    /// Ends the grant if it is still active, stamped with the store's clock,
    /// and returns it as it stands afterwards. `Expired` applies only once
    /// that clock has reached `expires_at`.
    async fn end(
        &self,
        id: &GuildLaunchGrantId,
        reason: GuildLaunchEndReason,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError>;
    /// Ends, as `owner`'s own revocation would, every grant of theirs that
    /// is still active and was given at or before `until`. Returns how
    /// many it ended. A grant given later is left as it is.
    async fn end_for_owner(&self, owner: &SubjectId, until: &str)
        -> Result<usize, GuildShareError>;
    /// Ends this one grant as its owner's own revocation would, if it is
    /// still active and was given at or before `until`. Returns whether it
    /// ended it.
    async fn end_if_given_by(
        &self,
        id: &GuildLaunchGrantId,
        until: &str,
    ) -> Result<bool, GuildShareError>;
    /// Whether a grant of `share` is stored that this version cannot
    /// read. Reading the share's grants then fails every time, which a
    /// store that is out of reach does only for a while.
    async fn unreadable(&self, share: &GuildShareId) -> Result<bool, GuildShareError> {
        let _ = share;
        Ok(false)
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::InMemoryGuildLaunchGrantStore;

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::*;
    use crate::guild_shares::launch::GuildLaunchGrantState::Active;
    use std::sync::Mutex;

    /// Grants in the order they were recorded, with a clock tests can set.
    #[derive(Default)]
    pub struct InMemoryGuildLaunchGrantStore {
        rows: Mutex<Vec<GuildLaunchGrant>>,
        clock: Mutex<Option<String>>,
    }

    impl InMemoryGuildLaunchGrantStore {
        /// Fixes the clock at `now`. Unset, it follows the system clock.
        pub fn set_now(&self, now: &str) {
            *self.clock.lock().unwrap() = Some(now.to_owned());
        }

        /// Every grant as it stands.
        pub fn rows(&self) -> Vec<GuildLaunchGrant> {
            self.rows.lock().unwrap().clone()
        }

        /// Changes the grant `id` in place, as one conditional write would.
        pub fn amend(&self, id: &GuildLaunchGrantId, change: impl FnOnce(&mut GuildLaunchGrant)) {
            let mut rows = self.rows.lock().unwrap();
            if let Some(row) = rows.iter_mut().find(|row| &row.grant_id == id) {
                change(row);
            }
        }

        fn clock(&self) -> Result<String, GuildShareError> {
            Ok(self
                .clock
                .lock()
                .map_err(|_| GuildShareError::Unavailable)?
                .clone()
                .unwrap_or_else(crate::now_rfc3339))
        }

        fn find(
            &self,
            matches: impl Fn(&GuildLaunchGrant) -> bool,
        ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
            let rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            Ok(rows.iter().find(|row| matches(row)).cloned())
        }
    }

    #[async_trait::async_trait]
    impl GuildLaunchGrantStore for InMemoryGuildLaunchGrantStore {
        async fn now(&self) -> Result<String, GuildShareError> {
            self.clock()
        }

        async fn insert(
            &self,
            grant: &GuildLaunchGrant,
        ) -> Result<GuildLaunchGrantInsert, GuildShareError> {
            grant.validate().map_err(|_| GuildShareError::Unavailable)?;
            let mut rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            let shared = |row: &&GuildLaunchGrant| row.share_id == grant.share_id;
            if rows
                .iter()
                .filter(shared)
                .any(|row| row.key_sha256 == grant.key_sha256)
            {
                return Ok(GuildLaunchGrantInsert::KeyUsed);
            }
            if rows.iter().filter(shared).any(|row| row.state == Active) {
                return Ok(GuildLaunchGrantInsert::ActiveExists);
            }
            rows.push(grant.clone());
            Ok(GuildLaunchGrantInsert::Inserted)
        }

        async fn get(
            &self,
            id: &GuildLaunchGrantId,
        ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
            self.find(|row| &row.grant_id == id)
        }

        async fn for_key(
            &self,
            share: &GuildShareId,
            key_sha256: &str,
        ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
            self.find(|row| &row.share_id == share && row.key_sha256 == key_sha256)
        }

        async fn active(
            &self,
            share: &GuildShareId,
        ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
            self.find(|row| &row.share_id == share && row.state == Active)
        }

        async fn list(
            &self,
            share: &GuildShareId,
            after: Option<&GuildLaunchGrant>,
            limit: usize,
        ) -> Result<Vec<GuildLaunchGrant>, GuildShareError> {
            let order = |row: &GuildLaunchGrant| (row.granted_at.clone(), row.grant_id.clone());
            let mut rows: Vec<_> = self
                .rows
                .lock()
                .map_err(|_| GuildShareError::Unavailable)?
                .iter()
                .filter(|row| {
                    &row.share_id == share && after.is_none_or(|after| order(row) < order(after))
                })
                .cloned()
                .collect();
            rows.sort_by_key(|row| std::cmp::Reverse(order(row)));
            rows.truncate(limit);
            Ok(rows)
        }

        async fn end(
            &self,
            id: &GuildLaunchGrantId,
            reason: GuildLaunchEndReason,
        ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
            let now = self.clock()?;
            let mut rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            let Some(row) = rows.iter_mut().find(|row| &row.grant_id == id) else {
                return Ok(None);
            };
            if reason != GuildLaunchEndReason::Expired || row.expires_at <= now {
                *row = row.ended(reason, now);
            }
            Ok(Some(row.clone()))
        }

        async fn end_for_owner(
            &self,
            owner: &SubjectId,
            until: &str,
        ) -> Result<usize, GuildShareError> {
            let now = self.clock()?;
            let mut rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            let mut ended = 0;
            for row in rows.iter_mut().filter(|row| {
                &row.owner == owner && row.state == Active && row.granted_at.as_str() <= until
            }) {
                *row = row.ended(GuildLaunchEndReason::Revoked, now.clone());
                ended += 1;
            }
            Ok(ended)
        }

        async fn end_if_given_by(
            &self,
            id: &GuildLaunchGrantId,
            until: &str,
        ) -> Result<bool, GuildShareError> {
            let now = self.clock()?;
            let mut rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            let row = rows.iter_mut().find(|row| {
                &row.grant_id == id && row.state == Active && row.granted_at.as_str() <= until
            });
            let Some(row) = row else {
                return Ok(false);
            };
            *row = row.ended(GuildLaunchEndReason::Revoked, now);
            Ok(true)
        }
    }
}
