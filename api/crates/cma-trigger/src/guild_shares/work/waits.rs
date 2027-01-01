//! Work that waits until its Agent's owner has answered a request for
//! access. The workspace keeps the work and knows of no such request, so
//! this side says when it goes on.
//!
//! What waits is recorded each time before the workspace is told to wait,
//! from the decision that the record of the held work has. An answer
//! that comes first ends the wait as well: the workspace remembers it.
//!
//! The workspace itself never ends such a wait, so the record is the only
//! thing that will. It has no end of its own: it goes once the workspace
//! has let the work go on, or has said that this is not to be done here.
use crate::guild_shares::{launch::GuildLaunchUse, GuildShareError, GuildShareId};
use async_trait::async_trait;
use std::{fmt, sync::Arc, time::Duration};

/// The longest the work waits for an answer, from the first of the requests
/// it waits for. A request without an answer ends sooner by
/// itself, and this holds when one does not end. The Agent is then told
/// that there is no answer, and says what it can do without it.
pub const ACCESS_WAIT_SECONDS: u64 = 7 * 86_400;
/// How long a claim on a record lasts unless it is given up sooner.
pub const WAIT_CLAIM_SECONDS: u64 = 60;
/// The most requests of one turn that are waited for by name.
pub const MAX_WAITED_REQUESTS: usize = 16;

/// How a request for access stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildAccessStanding {
    /// Its owner has not answered, or what they granted is not in place.
    Open,
    Granted,
    Denied,
    /// Its owner did not answer while the request was good.
    Expired,
    /// It was granted, and could not be put in place.
    Failed,
}

/// One request an Agent put to its owner.
#[derive(Clone, PartialEq, Eq)]
pub struct GuildAccessAsked {
    pub id: String,
    pub services: Vec<String>,
    pub standing: GuildAccessStanding,
    /// The turn that asked was told how it came out.
    pub told: bool,
    /// When it was made, in seconds.
    pub asked_at: u64,
}

/// What an Agent asks its owner for is between the two.
impl fmt::Debug for GuildAccessAsked {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.standing, formatter)
    }
}

impl GuildAccessAsked {
    pub fn open(&self) -> bool {
        self.standing == GuildAccessStanding::Open
    }
}

/// Failures are `GuildShareError::Unavailable`: how a request stands could
/// not be read now, and nothing may be assumed from that.
#[async_trait]
pub trait GuildAccessRequests: Send + Sync {
    /// The requests that the turn of `used` made, and no others.
    async fn asked(&self, used: &GuildLaunchUse) -> Result<Vec<GuildAccessAsked>, GuildShareError>;
    /// Those of `requests` that the share's Agent made and that are still
    /// on record.
    async fn standing(
        &self,
        share: &GuildShareId,
        requests: &[String],
    ) -> Result<Vec<GuildAccessAsked>, GuildShareError>;
}

/// Work that waits, as it is written down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildWaitOpening {
    pub share_id: GuildShareId,
    pub guild_workspace_id: String,
    pub agent_ref: String,
    pub work_item_id: String,
    /// The workspace's id for the attempt that ended with the wait.
    pub run_id: String,
    pub requests: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildWait {
    pub work: GuildWaitOpening,
    /// The time when the record was claimed or read, in seconds.
    pub now: u64,
    /// When the work goes on without an answer.
    pub until: u64,
    /// Times the workspace turned the telling away for now.
    pub refusals: u32,
    pub claim: u64,
}

impl GuildWait {
    /// What makes telling the workspace the same telling each time. Told
    /// another way, or told again after it was turned away, it is another.
    pub fn key(&self, word: &str) -> String {
        format!("{}-{word}-{}", self.work.run_id, self.refusals)
    }
}

/// Failures are `GuildShareError::Unavailable`, as for held work.
#[async_trait]
pub trait GuildWaitStore: Send + Sync {
    /// Writes the wait down, due at once and over at `until`, unless its
    /// attempt has one.
    async fn open(&self, work: &GuildWaitOpening, until: u64) -> Result<(), GuildShareError>;
    /// The wait that one of `runs` of the share ended with, the one with
    /// the latest deadline first. It is only read.
    async fn of(
        &self,
        share: &GuildShareId,
        runs: &[String],
    ) -> Result<Option<GuildWait>, GuildShareError>;
    /// Claims the wait that has been due longest and that nobody holds a
    /// claim on.
    async fn claim(&self) -> Result<Option<GuildWait>, GuildShareError>;
    /// Gives the claim up and makes the wait due `again_in` from now.
    /// `refused` counts a telling the workspace turned away.
    async fn rest(
        &self,
        claimed: &GuildWait,
        again_in: Duration,
        refused: bool,
    ) -> Result<(), GuildShareError>;
    /// Removes the wait: the work goes on, or is no longer this side's.
    async fn close(&self, claimed: &GuildWait) -> Result<(), GuildShareError>;
}

/// What came of telling a workspace that work goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildResumeAnswer {
    /// The workspace offers the work again.
    Resumed,
    /// The work does not wait for this any more, and the workspace says
    /// so: someone else has it, it was closed, or a person let it go on.
    /// That its Agent is out of the workspace does not end the wait.
    Over,
    /// The workspace is stopped, and takes the same telling once it is not.
    Stopped,
    /// The workspace turned this telling away, and nothing it said means
    /// that the work does not wait any more. Told anew it may take it.
    Refused,
    /// Nothing is known, or it is to be told again as it is, at least as
    /// long from now as the workspace said.
    Later(Option<Duration>),
}

/// What the rounds need to let work wait for access: how requests stand,
/// and the work that waits for them.
#[derive(Clone)]
pub struct GuildAccessWaits {
    /// Whether Agents are told with new work that it can wait. Work whose
    /// Agent was told so waits, and goes on, either way.
    pub begin: bool,
    pub requests: Arc<dyn GuildAccessRequests>,
    pub waits: Arc<dyn GuildWaitStore>,
}

#[cfg(test)]
pub use memory::InMemoryGuildWaitStore;

#[cfg(test)]
mod memory {
    use super::*;
    use std::{collections::BTreeMap, sync::Mutex};

    struct Row {
        wait: GuildWait,
        due_at: u64,
        claimed_until: u64,
    }

    /// Waits by the workspace's id for the attempt, with a clock tests can
    /// set, in seconds.
    #[derive(Default)]
    pub struct InMemoryGuildWaitStore {
        rows: Mutex<BTreeMap<String, Row>>,
        now: Mutex<u64>,
        down: Mutex<bool>,
        unknown: Mutex<usize>,
    }

    impl InMemoryGuildWaitStore {
        /// So many of the next waits are written, and their writer does
        /// not hear of it.
        pub fn lose_writes(&self, writes: usize) {
            *self.unknown.lock().unwrap() = writes;
        }

        pub fn set_now(&self, seconds: u64) {
            *self.now.lock().unwrap() = seconds;
        }

        pub fn advance(&self, seconds: u64) {
            *self.now.lock().unwrap() += seconds;
        }

        pub fn set_down(&self, down: bool) {
            *self.down.lock().unwrap() = down;
        }

        pub fn waiting(&self) -> Vec<GuildWaitOpening> {
            let rows = self.rows.lock().unwrap();
            rows.values().map(|row| row.wait.work.clone()).collect()
        }

        /// When each wait is over, by the ids of the attempts.
        pub fn ends(&self) -> Vec<u64> {
            let rows = self.rows.lock().unwrap();
            rows.values().map(|row| row.wait.until).collect()
        }

        fn up(&self) -> Result<u64, GuildShareError> {
            match *self.down.lock().unwrap() {
                true => Err(GuildShareError::Unavailable),
                false => Ok(*self.now.lock().unwrap()),
            }
        }
    }

    #[async_trait]
    impl GuildWaitStore for InMemoryGuildWaitStore {
        async fn open(&self, work: &GuildWaitOpening, until: u64) -> Result<(), GuildShareError> {
            let now = self.up()?;
            let mut rows = self.rows.lock().unwrap();
            rows.entry(work.run_id.clone()).or_insert_with(|| Row {
                wait: GuildWait {
                    work: work.clone(),
                    now,
                    until,
                    refusals: 0,
                    claim: 0,
                },
                due_at: now,
                claimed_until: now,
            });
            let mut unknown = self.unknown.lock().unwrap();
            if *unknown > 0 {
                *unknown -= 1;
                return Err(GuildShareError::Unavailable);
            }
            Ok(())
        }

        async fn of(
            &self,
            share: &GuildShareId,
            runs: &[String],
        ) -> Result<Option<GuildWait>, GuildShareError> {
            if runs.is_empty() {
                return Ok(None);
            }
            let now = self.up()?;
            let rows = self.rows.lock().unwrap();
            let waits = runs.iter().filter_map(|run| rows.get(run));
            let waits = waits.map(|row| &row.wait);
            let wait = waits.filter(|wait| &wait.work.share_id == share);
            Ok(wait.max_by_key(|wait| wait.until).cloned().map(|mut wait| {
                wait.now = now;
                wait
            }))
        }

        async fn claim(&self) -> Result<Option<GuildWait>, GuildShareError> {
            let now = self.up()?;
            let mut rows = self.rows.lock().unwrap();
            let due = rows
                .values_mut()
                .filter(|row| row.due_at <= now && row.claimed_until <= now)
                .min_by_key(|row| row.due_at);
            Ok(due.map(|row| {
                row.claimed_until = now + WAIT_CLAIM_SECONDS;
                row.wait.claim += 1;
                row.wait.now = now;
                row.wait.clone()
            }))
        }

        async fn rest(
            &self,
            claimed: &GuildWait,
            again_in: Duration,
            refused: bool,
        ) -> Result<(), GuildShareError> {
            let now = self.up()?;
            let mut rows = self.rows.lock().unwrap();
            let row = rows.get_mut(&claimed.work.run_id);
            if let Some(row) = row.filter(|row| row.wait.claim == claimed.claim) {
                row.claimed_until = now;
                row.due_at = now + again_in.as_secs();
                row.wait.refusals += u32::from(refused);
            }
            Ok(())
        }

        async fn close(&self, claimed: &GuildWait) -> Result<(), GuildShareError> {
            self.up()?;
            let mut rows = self.rows.lock().unwrap();
            let same = |row: &Row| row.wait.claim == claimed.claim;
            if rows.get(&claimed.work.run_id).is_some_and(same) {
                rows.remove(&claimed.work.run_id);
            }
            Ok(())
        }
    }
}
