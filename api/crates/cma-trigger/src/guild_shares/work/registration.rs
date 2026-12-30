//! What this service has told a workspace of each share, kept so that the
//! workspace is told once, and again only when something changed or a day
//! has passed. A record holds ids and states, and names no person: a name
//! that changed reaches the workspace when the listing is next told.
//!
//! A record is worked on by whoever claims it. What is about to be told is
//! recorded before it is told, so a share that may have been listed is
//! never left without being taken back.
//!
//! A record is not kept for ever on the strength of nothing. One the
//! workspace was never told of, and one whose share was erased with its
//! owner's account, go when `WITHDRAWAL_KEPT_SECONDS` have passed, whether
//! or not any round runs.
use super::listing::{GuildAvailability, GuildListingRefusal};
use crate::guild_shares::{launch::ARCHIVE_TODO_SECONDS, GuildShareError, GuildShareId};
use async_trait::async_trait;
use std::time::Duration;

/// A listing the workspace confirmed is told again after a day, whether or
/// not anything changed.
pub const REFRESH_SECONDS: u64 = 86_400;
/// How long a claim keeps others from a record. Longer than one call to a
/// workspace and the sign-in before it can take.
pub const CLAIM_SECONDS: u64 = 60;
/// A share that could not be taken back is given up on when the notice
/// that it was owed would be.
pub const WITHDRAWAL_KEPT_SECONDS: u64 = ARCHIVE_TODO_SECONDS;

/// What this service last set out to tell the workspace of a share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildTold {
    /// Listed, as taking work this way.
    Listed {
        availability: GuildAvailability,
    },
    Withdrawn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildRegistration {
    pub share_id: GuildShareId,
    pub guild_workspace_id: String,
    /// The workspace's own id for the listed Agent, once it has given one.
    pub agent_ref: Option<String>,
    /// Recorded before it is told. `None` is proof that the workspace was
    /// never told anything of the share.
    pub told: Option<GuildTold>,
    /// What was last set out to be told said that the Agent hands in the
    /// values a workspace asks for with work.
    pub told_values: bool,
    /// Whether the workspace has confirmed `told`.
    pub confirmed: bool,
    /// Whether it confirmed longer ago than `REFRESH_SECONDS`.
    pub stale: bool,
    /// Attempts that failed since the workspace last confirmed anything.
    pub attempts: u32,
    /// Why the workspace last refused, until it confirms.
    pub refusal: Option<GuildListingRefusal>,
    /// How long the share still waits before it takes work again, after
    /// work it could not start.
    pub cooling: Option<Duration>,
    /// How often the workspace has said that the listed Agent changed.
    pub hints: u64,
    /// How many of those times had been looked into when the record was
    /// read.
    pub heeded: u64,
    /// The workspace's connection to this service changed since the
    /// listing was last confirmed.
    pub reconnected: bool,
    /// Moves with every claim. Whoever holds an earlier one writes nothing.
    pub claim: u64,
}

impl GuildRegistration {
    /// Whether the workspace said that the listed Agent changed, and how
    /// it stands there has not been asked since.
    pub const fn questioned(&self) -> bool {
        self.hints > self.heeded
    }
}

/// How an attempt on a claimed record ended. Each gives the claim up.
///
/// `look_again` is how soon what the listing says may have to change with
/// nothing else happening: a wait that runs out, a day that begins. The
/// record is due then, if that is sooner. A step that confirms how the
/// listing stands also settles what the record was read as asked: what
/// the workspace said of the Agent up to then, and that its connection
/// changed. What it says while the step is taken stays asked, and the
/// record is due at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildRegistrationStep {
    /// The workspace confirmed what it was told. Due again when the
    /// confirmation is stale.
    Confirmed {
        agent_ref: String,
        look_again: Option<Duration>,
    },
    /// There was nothing new to tell, and nothing stands in the way any
    /// more that did. Due again when the confirmation it has is stale.
    Unchanged { look_again: Option<Duration> },
    /// Nothing may be told yet.
    Waiting(Duration),
    /// The workspace did not confirm.
    Failed {
        refusal: Option<GuildListingRefusal>,
        again_in: Duration,
    },
}

/// Failures are `GuildShareError::Unavailable`: nothing may be assumed.
#[async_trait]
pub trait GuildRegistrationStore: Send + Sync {
    /// Those of `shares` that have a record.
    async fn enrolled(&self, shares: &[GuildShareId])
        -> Result<Vec<GuildShareId>, GuildShareError>;
    /// Gives the share a record that is due at once, unless it has one.
    /// Until something is told of the share, the record is kept no longer
    /// than a withdrawal that cannot be made.
    async fn enroll(
        &self,
        share: &GuildShareId,
        guild_workspace_id: &str,
    ) -> Result<(), GuildShareError>;
    async fn get(&self, share: &GuildShareId)
        -> Result<Option<GuildRegistration>, GuildShareError>;
    /// One record that is due and unclaimed, claimed for `CLAIM_SECONDS`.
    async fn claim(&self) -> Result<Option<GuildRegistration>, GuildShareError>;
    /// As `intend` for a listing that says the Agent hands in the values
    /// a workspace asks for. `intend` records one that does not say so.
    async fn intend_valued(
        &self,
        held: &GuildRegistration,
        told: &GuildTold,
    ) -> Result<bool, GuildShareError>;
    /// Records what is about to be told, unconfirmed. Setting out to
    /// withdraw starts the time the record is kept at most, and forgets
    /// the id the workspace knew the share by; setting out to list ends
    /// that time. False when the claim is no longer this one, and for
    /// a listing when the share was erased with its owner's account: what
    /// was read of it before then lists nothing.
    async fn intend(
        &self,
        held: &GuildRegistration,
        told: &GuildTold,
    ) -> Result<bool, GuildShareError>;
    /// False when the claim is no longer this one.
    async fn settle(
        &self,
        held: &GuildRegistration,
        step: &GuildRegistrationStep,
    ) -> Result<bool, GuildShareError>;
    /// Removes the record. False when the claim is no longer this one.
    async fn remove(&self, held: &GuildRegistration) -> Result<bool, GuildShareError>;
    /// Makes a record due now if nothing has failed on it since the
    /// workspace last confirmed. One that is waiting out a failure keeps
    /// its time.
    async fn hasten(&self, share: &GuildShareId) -> Result<(), GuildShareError>;
    /// Makes due now, as `hasten` does, every listing whose record says
    /// otherwise of values than `valued`: whether it was told as one of an
    /// Agent that hands in the values a workspace asks for.
    async fn hasten_unlike(&self, valued: bool) -> Result<(), GuildShareError>;
}

#[cfg(test)]
pub use memory::InMemoryGuildRegistrationStore;

#[cfg(test)]
pub(super) mod memory {
    use super::*;
    use std::{
        collections::BTreeMap,
        sync::{
            atomic::{AtomicBool, Ordering},
            Mutex,
        },
    };

    pub(in crate::guild_shares::work) struct Row {
        pub record: GuildRegistration,
        pub due_at: u64,
        pub claimed_until: u64,
        pub confirmed_at: Option<u64>,
        kept_until: Option<u64>,
        share_erased: bool,
        /// Until when the share takes no work, how often in a row it
        /// could not start any, and the work that was last counted.
        pub cool_until: u64,
        pub cool_step: u32,
        pub cooled_for: Option<String>,
        /// When the workspace's open work is next looked for.
        pub sweep_due: u64,
    }

    impl Row {
        /// The record as it reads at `now`.
        pub fn read(&self, now: u64) -> GuildRegistration {
            let left = self.cool_until.saturating_sub(now);
            GuildRegistration {
                cooling: (left > 0).then(|| Duration::from_secs(left)),
                ..self.record.clone()
            }
        }
    }

    /// Records with a clock tests move. A record kept past its time is
    /// removed when the clock passes it.
    #[derive(Default)]
    pub struct InMemoryGuildRegistrationStore {
        rows: Mutex<BTreeMap<String, Row>>,
        now: Mutex<u64>,
        failing: AtomicBool,
    }

    impl InMemoryGuildRegistrationStore {
        /// Moves the clock on.
        pub fn advance(&self, seconds: u64) {
            let mut now = self.now.lock().unwrap();
            *now += seconds;
            let now = *now;
            self.rows
                .lock()
                .unwrap()
                .retain(|_, row| row.kept_until.is_none_or(|until| until > now));
        }

        /// Every record as it stands, by share.
        pub fn rows(&self) -> Vec<GuildRegistration> {
            let now = *self.now.lock().unwrap();
            let rows = self.rows.lock().unwrap();
            rows.values().map(|row| row.read(now)).collect()
        }

        /// Seconds until the share's record is due, zero when it is.
        pub fn due_in(&self, share: &GuildShareId) -> Option<u64> {
            let now = *self.now.lock().unwrap();
            let rows = self.rows.lock().unwrap();
            let row = rows.get(share.as_str())?;
            Some(row.due_at.max(row.claimed_until).saturating_sub(now))
        }

        /// What erasing the share with its owner's account does to its
        /// record: nothing of it is listed again, the time it is kept at
        /// most starts unless it is running, and it is due at once unless
        /// it is waiting out a failure.
        pub fn share_erased(&self, share: &GuildShareId) {
            let now = *self.now.lock().unwrap();
            if let Some(row) = self.rows.lock().unwrap().get_mut(share.as_str()) {
                row.share_erased = true;
                row.kept_until = row.kept_until.or(Some(now + WITHDRAWAL_KEPT_SECONDS));
                if row.record.attempts == 0 {
                    row.due_at = row.due_at.min(now);
                }
            }
        }

        /// What a version that lists Agents as handing values in leaves
        /// on the record of a listing it told so.
        pub fn told_values(&self, share: &GuildShareId) {
            if let Some(row) = self.rows.lock().unwrap().get_mut(share.as_str()) {
                row.record.told_values = true;
            }
        }

        /// Makes every call fail, or work again.
        pub fn fail(&self, failing: bool) {
            self.failing.store(failing, Ordering::SeqCst);
        }

        pub(in crate::guild_shares::work) fn open(
            &self,
        ) -> Result<(std::sync::MutexGuard<'_, BTreeMap<String, Row>>, u64), GuildShareError>
        {
            if self.failing.load(Ordering::SeqCst) {
                return Err(GuildShareError::Unavailable);
            }
            let now = *self.now.lock().map_err(|_| GuildShareError::Unavailable)?;
            let rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            Ok((rows, now))
        }
    }

    /// The record `claimed` was taken from, if that claim still stands.
    fn held<'a>(
        rows: &'a mut BTreeMap<String, Row>,
        claimed: &GuildRegistration,
    ) -> Option<&'a mut Row> {
        rows.get_mut(claimed.share_id.as_str())
            .filter(|row| row.record.claim == claimed.claim)
    }

    #[async_trait]
    impl GuildRegistrationStore for InMemoryGuildRegistrationStore {
        async fn enrolled(
            &self,
            shares: &[GuildShareId],
        ) -> Result<Vec<GuildShareId>, GuildShareError> {
            let (rows, _) = self.open()?;
            let known = |share: &&GuildShareId| rows.contains_key(share.as_str());
            Ok(shares.iter().filter(known).cloned().collect())
        }

        async fn enroll(
            &self,
            share: &GuildShareId,
            guild_workspace_id: &str,
        ) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.open()?;
            rows.entry(share.to_string()).or_insert_with(|| Row {
                record: GuildRegistration {
                    share_id: share.clone(),
                    guild_workspace_id: guild_workspace_id.to_owned(),
                    agent_ref: None,
                    told: None,
                    told_values: false,
                    confirmed: false,
                    stale: false,
                    attempts: 0,
                    refusal: None,
                    cooling: None,
                    hints: 0,
                    heeded: 0,
                    reconnected: false,
                    claim: 0,
                },
                due_at: now,
                claimed_until: now,
                confirmed_at: None,
                kept_until: Some(now + WITHDRAWAL_KEPT_SECONDS),
                share_erased: false,
                cool_until: 0,
                cool_step: 0,
                cooled_for: None,
                sweep_due: 0,
            });
            Ok(())
        }

        async fn get(
            &self,
            share: &GuildShareId,
        ) -> Result<Option<GuildRegistration>, GuildShareError> {
            let (rows, now) = self.open()?;
            Ok(rows.get(share.as_str()).map(|row| row.read(now)))
        }

        async fn claim(&self) -> Result<Option<GuildRegistration>, GuildShareError> {
            let (mut rows, now) = self.open()?;
            let due = rows
                .values_mut()
                .filter(|row| row.due_at <= now && row.claimed_until <= now)
                .min_by_key(|row| row.due_at);
            let Some(row) = due else {
                return Ok(None);
            };
            row.claimed_until = now + CLAIM_SECONDS;
            row.record.claim += 1;
            row.record.stale = row
                .confirmed_at
                .is_some_and(|at| at + REFRESH_SECONDS <= now);
            Ok(Some(row.read(now)))
        }

        async fn intend_valued(
            &self,
            claimed: &GuildRegistration,
            told: &GuildTold,
        ) -> Result<bool, GuildShareError> {
            let written = self.intend(claimed, told).await?;
            let (mut rows, _) = self.open()?;
            if let Some(row) = held(&mut rows, claimed).filter(|_| written) {
                row.record.told_values = matches!(told, GuildTold::Listed { .. });
            }
            Ok(written)
        }

        async fn intend(
            &self,
            claimed: &GuildRegistration,
            told: &GuildTold,
        ) -> Result<bool, GuildShareError> {
            let (mut rows, now) = self.open()?;
            let Some(row) = held(&mut rows, claimed) else {
                return Ok(false);
            };
            row.kept_until = match told {
                GuildTold::Listed { .. } if row.share_erased => return Ok(false),
                GuildTold::Listed { .. } => None,
                GuildTold::Withdrawn => row.kept_until.or(Some(now + WITHDRAWAL_KEPT_SECONDS)),
            };
            if *told == GuildTold::Withdrawn {
                row.record.agent_ref = None;
            }
            row.record.told = Some(told.clone());
            row.record.told_values = false;
            row.record.confirmed = false;
            Ok(true)
        }

        async fn settle(
            &self,
            claimed: &GuildRegistration,
            step: &GuildRegistrationStep,
        ) -> Result<bool, GuildShareError> {
            let (mut rows, now) = self.open()?;
            let Some(row) = held(&mut rows, claimed) else {
                return Ok(false);
            };
            row.claimed_until = now;
            let sooner = |due: u64, look_again: &Option<Duration>| {
                look_again.map_or(due, |again| due.min(now + again.as_secs()))
            };
            match step {
                GuildRegistrationStep::Confirmed {
                    agent_ref,
                    look_again,
                } => {
                    row.record.agent_ref = Some(agent_ref.clone());
                    row.record.confirmed = true;
                    row.record.attempts = 0;
                    row.record.refusal = None;
                    row.confirmed_at = Some(now);
                    row.due_at = sooner(now + REFRESH_SECONDS, look_again);
                }
                GuildRegistrationStep::Unchanged { look_again } => {
                    let stale = row.confirmed_at.unwrap_or(now) + REFRESH_SECONDS;
                    row.due_at = sooner(stale, look_again);
                    row.record.attempts = 0;
                    row.record.refusal = None;
                }
                GuildRegistrationStep::Waiting(again_in) => {
                    row.due_at = now + again_in.as_secs();
                }
                GuildRegistrationStep::Failed { refusal, again_in } => {
                    row.record.attempts = row.record.attempts.saturating_add(1);
                    row.record.refusal = *refusal;
                    row.due_at = now + again_in.as_secs();
                }
            }
            let settles = matches!(
                step,
                GuildRegistrationStep::Confirmed { .. } | GuildRegistrationStep::Unchanged { .. }
            );
            if settles {
                row.record.heeded = claimed.hints;
                row.record.reconnected = false;
                if row.record.questioned() {
                    row.due_at = now;
                }
            }
            row.record.stale = false;
            Ok(true)
        }

        async fn remove(&self, claimed: &GuildRegistration) -> Result<bool, GuildShareError> {
            let (mut rows, _) = self.open()?;
            if held(&mut rows, claimed).is_none() {
                return Ok(false);
            }
            rows.remove(claimed.share_id.as_str());
            Ok(true)
        }

        async fn hasten(&self, share: &GuildShareId) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.open()?;
            if let Some(row) = rows.get_mut(share.as_str()) {
                if row.record.attempts == 0 {
                    row.due_at = row.due_at.min(now);
                }
            }
            Ok(())
        }

        async fn hasten_unlike(&self, valued: bool) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.open()?;
            let listed = |row: &&mut Row| matches!(row.record.told, Some(GuildTold::Listed { .. }));
            let unlike = rows
                .values_mut()
                .filter(listed)
                .filter(|row| row.record.told_values != valued && row.record.attempts == 0);
            for row in unlike {
                row.due_at = row.due_at.min(now);
            }
            Ok(())
        }
    }
}
