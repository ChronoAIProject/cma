//! Work a share has taken from its workspace and not yet given back. A
//! share has one record at most, from the moment the work is asked for
//! until the workspace has heard how it came out. The record holds ids,
//! states and times. Only while a question is unconfirmed does it also
//! keep its screened request, for byte-for-byte replay.
//!
//! Whoever works on a record claims it first, and every write after that
//! names the claim. Times are the store's own, in seconds, so replicas
//! whose clocks differ agree on when the workspace stops waiting.
use super::values::GuildValues;
use crate::guild_shares::{GuildShareError, GuildShareId};
use async_trait::async_trait;
use std::time::Duration;

/// How long the workspace keeps work for a holder it does not hear from.
pub const HOLD_SECONDS: u64 = 300;
/// How often the workspace is told that work is still held.
pub const KEEP_SECONDS: u64 = 100;
/// A claim on a record lasts this long unless it is given up sooner.
pub const RUN_CLAIM_SECONDS: u64 = 60;
/// A record goes this long after the workspace last confirmed work that
/// is still to be done, whatever works on it. The workspace answers a
/// repeated asking the same way for as long, and no longer. Once the
/// ending is being told, or the work was taken back, the time left does
/// not grow any more.
pub const RUN_KEPT_SECONDS: u64 = 7 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildRunPhase {
    /// The work was asked for and no answer is known.
    Claiming,
    /// The workspace gave the work to the share.
    Held,
    /// The workspace took the work back. It is told nothing more unless
    /// it still takes what was finished, and the record waits for the turn
    /// to stop.
    Lost,
    /// How the work came out is decided, and the workspace is being told.
    Finishing,
}

impl GuildRunPhase {
    pub const ALL: [Self; 4] = [Self::Claiming, Self::Held, Self::Lost, Self::Finishing];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claiming => "claiming",
            Self::Held => "held",
            Self::Lost => "lost",
            Self::Finishing => "finishing",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|phase| phase.as_str() == value)
    }
}

/// What a turn used, as its Agent's own record counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuildTokens {
    pub input: u64,
    pub output: u64,
}

/// How held work is given up. Everything said with it is one of a fixed
/// set of words, except the answer of a turn that finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildRunEnd {
    /// The turn finished by itself. `withheld` when its answer could not
    /// be looked through for credentials: the workspace is then told
    /// where the answer is and not what it says.
    Done {
        withheld: bool,
    },
    /// Another attempt may do better. `counts` says whether this one is
    /// held against the work.
    GivenBack {
        why: String,
        counts: bool,
    },
    /// It went wrong. `again` says whether trying again could help.
    Failed {
        code: String,
        again: bool,
    },
    /// Nothing can happen until a person acts.
    Waiting,
    /// The turn finished, and the workspace does not take what it made
    /// while work that came of this work is open. The workspace keeps
    /// the work until that has closed.
    WaitingForWork,
    WaitingForAnswer {
        ask_id: String,
    },
}

/// The ending decided for held work, kept so that it is told the same way
/// however often it has to be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildRunEnding {
    /// What makes telling it the same telling each time.
    pub key: String,
    pub end: GuildRunEnd,
    pub tokens: Option<GuildTokens>,
}

/// The workspace's own names for held work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildRunHold {
    pub run_id: String,
    /// Carried by every word about the work. The workspace hears nobody
    /// who names another number.
    pub fence: u64,
}

/// A turn can put one question. A repeated request observes the same
/// decision. Never expose the request or its fingerprint in diagnostics.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuildQuestion {
    /// End renewals if the turn has still not stopped by the end of
    /// the lease it held when asking. Subsequent keeps never move this.
    pub renew_until: u64,
    pub fingerprint: String,
    pub state: GuildQuestionState,
}

impl std::fmt::Debug for GuildQuestion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GuildQuestion")
    }
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuildQuestionState {
    Pending(String),
    Posted(String),
    Limit,
    Refused,
    Screen,
    Over,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildRun {
    pub share_id: GuildShareId,
    pub guild_workspace_id: String,
    /// The workspace's id for the Agent the share is listed as.
    pub agent_ref: String,
    pub work_item_id: String,
    /// What makes asking for the work the same asking each time.
    pub ask_key: String,
    pub phase: GuildRunPhase,
    /// Present once the workspace gave the work.
    pub hold: Option<GuildRunHold>,
    pub question: Option<GuildQuestion>,
    /// What the turn gave for the values the work asks for. `None` until
    /// it gave a set.
    pub values: Option<GuildValues>,
    /// Present exactly in `Finishing`.
    pub ending: Option<GuildRunEnding>,
    /// The store's clock when the record was claimed.
    pub now: u64,
    /// When the record was first taken up to ask for the work.
    pub asked_at: u64,
    /// When the workspace gave the work.
    pub taken_at: Option<u64>,
    /// From when the workspace counts its waiting: the last time it was
    /// told and confirmed, or the first asking.
    pub held_from: u64,
    /// When the workspace is to be told next that the work is held.
    /// `None` once it is no longer told.
    pub keep_due: Option<u64>,
    /// Tries since the workspace last gave an answer.
    pub attempts: u32,
    /// Those who run the workspaces' service stopped the workspace while
    /// the work was held. The work is stopped and given back, and the
    /// workspace is not told meanwhile that it is held: told so, a
    /// stopped workspace ends the work before what it used is known.
    pub halted: bool,
    pub claim: u64,
}

impl GuildRun {
    /// When the workspace stops waiting, as this side counts it.
    pub const fn held_until(&self) -> u64 {
        self.held_from + HOLD_SECONDS
    }

    /// Whether `change` gives the record its full time again: the
    /// workspace confirmed work that is still to be done.
    pub fn keeps(&self, change: &GuildRunChange) -> bool {
        let confirmed = matches!(change, GuildRunChange::Taken(_) | GuildRunChange::Kept);
        crate::rules::guild_renewal(
            matches!(self.phase, GuildRunPhase::Claiming | GuildRunPhase::Held),
            confirmed,
        )
    }

    /// The record as `change` leaves it.
    pub fn with(&self, change: &GuildRunChange) -> Self {
        let mut next = self.clone();
        match change {
            GuildRunChange::Taken(hold) => {
                next.phase = GuildRunPhase::Held;
                next.hold = Some(hold.clone());
                next.taken_at = Some(self.now);
                next.keep_due = Some(self.held_from + KEEP_SECONDS);
            }
            GuildRunChange::Kept => {
                next.held_from = self.now;
                next.keep_due = Some(self.now + KEEP_SECONDS);
            }
            GuildRunChange::Unkept => next.keep_due = None,
            GuildRunChange::Lost => {
                next.phase = GuildRunPhase::Lost;
                next.keep_due = None;
            }
            GuildRunChange::Question(question) => next.question = Some(question.clone()),
            GuildRunChange::Finishing(ending) => {
                next.question = None;
                next.phase = GuildRunPhase::Finishing;
                next.ending = Some(ending.clone());
            }
        }
        next.attempts = 0;
        next
    }
}

/// What is written to a claimed record while it stays claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildRunChange {
    /// The workspace gave the work.
    Taken(GuildRunHold),
    /// The workspace confirmed that it still counts the work as held. Its
    /// waiting runs again from when the record was claimed, which is
    /// before it was told.
    Kept,
    /// The workspace is no longer told that the work is held.
    Unkept,
    /// The workspace took the work back.
    Lost,
    /// Replace the pending request with its receipt.
    Question(GuildQuestion),
    /// How the work came out is decided, or is to be told under a new key.
    Finishing(GuildRunEnding),
}

/// Work that is to be asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildRunOpening {
    pub share_id: GuildShareId,
    pub guild_workspace_id: String,
    pub agent_ref: String,
    pub work_item_id: String,
    pub ask_key: String,
}

/// Failures are `GuildShareError::Unavailable`: the answer is unknown and
/// nothing may be assumed from it.
#[async_trait]
pub trait GuildRunStore: Send + Sync {
    /// Records that the work is to be asked for, due at once, unless the
    /// share has a record. Says whether it was recorded.
    async fn open(&self, work: &GuildRunOpening) -> Result<bool, GuildShareError>;
    /// The share's record as it stands, claimed or not.
    async fn get(&self, share: &GuildShareId) -> Result<Option<GuildRun>, GuildShareError>;
    /// Reserve the first question on this exact live hold, taking a fresh
    /// claim so a worker with an older view cannot submit the turn.
    async fn reserve_question(
        &self,
        run: &GuildRun,
        question: &GuildQuestion,
    ) -> Result<Option<GuildRun>, GuildShareError>;
    /// Writes what the turn gave for its values on this exact live hold,
    /// over what `run` read there, taking a fresh claim so a worker with
    /// an older view cannot end the work without them. `None` when the
    /// record is no longer as `run` read it.
    async fn record_values(
        &self,
        run: &GuildRun,
        values: &GuildValues,
    ) -> Result<Option<GuildRun>, GuildShareError>;
    /// Claims the record that has been due longest and that nobody holds a
    /// claim on.
    async fn claim(&self) -> Result<Option<GuildRun>, GuildShareError>;
    /// Writes `change` if the claim still stands, and says whether it did.
    /// The record then reads as `claimed.with(change)`.
    async fn change(
        &self,
        claimed: &GuildRun,
        change: &GuildRunChange,
    ) -> Result<bool, GuildShareError>;
    /// Gives the claim up and makes the record due `again_in` from now.
    /// `unanswered` counts a try the workspace gave no answer to.
    async fn rest(
        &self,
        claimed: &GuildRun,
        again_in: Duration,
        unanswered: bool,
    ) -> Result<bool, GuildShareError>;
    /// Removes the record: the workspace has heard how the work came out,
    /// or has nothing more to hear.
    async fn close(&self, claimed: &GuildRun) -> Result<bool, GuildShareError>;
    /// The workspace may no longer count the work it gave as `run_id` as
    /// held. If the record still has it as held, the workspace is asked
    /// at once, and its answer decides. A record that is past holding
    /// the work, or holds other work, is left as it is.
    async fn hasten(&self, run_id: &str) -> Result<(), GuildShareError>;
    /// Marks all work held from the workspace as `halted`, and has it
    /// looked at now.
    async fn halt(&self, guild_workspace_id: &str) -> Result<(), GuildShareError>;
}

#[cfg(test)]
pub use memory::InMemoryGuildRunStore;

#[cfg(test)]
mod memory {
    use super::*;
    use std::{
        collections::BTreeMap,
        sync::{Mutex, MutexGuard},
    };

    struct Row {
        record: GuildRun,
        due_at: u64,
        claimed_until: u64,
        kept_until: u64,
    }

    /// Records by share id, with a clock tests can set, in seconds.
    #[derive(Default)]
    pub struct InMemoryGuildRunStore {
        rows: Mutex<BTreeMap<String, Row>>,
        now: Mutex<u64>,
        down: Mutex<bool>,
    }

    impl InMemoryGuildRunStore {
        pub fn set_now(&self, seconds: u64) {
            *self.now.lock().unwrap() = seconds;
        }

        pub fn advance(&self, seconds: u64) {
            *self.now.lock().unwrap() += seconds;
        }

        pub fn now(&self) -> u64 {
            *self.now.lock().unwrap()
        }

        /// Makes every call fail, as a store out of reach does.
        pub fn set_down(&self, down: bool) {
            *self.down.lock().unwrap() = down;
        }

        /// Ends every claim, as time or a lost replica would.
        pub fn release_claims(&self) {
            let mut rows = self.rows.lock().unwrap();
            for row in rows.values_mut() {
                row.claimed_until = 0;
            }
        }

        /// Writes `values` to the record of `share` beside a fresh claim,
        /// as a version that takes values from a turn writes them.
        pub fn give_values(&self, share: &GuildShareId, values: GuildValues) {
            let mut rows = self.rows.lock().unwrap();
            let row = rows.get_mut(share.as_str()).expect("a record of the share");
            row.record.claim += 1;
            row.record.values = Some(values);
        }

        pub fn len(&self) -> usize {
            self.rows.lock().unwrap().len()
        }

        pub fn is_empty(&self) -> bool {
            self.len() == 0
        }

        fn opened(&self) -> Result<(MutexGuard<'_, BTreeMap<String, Row>>, u64), GuildShareError> {
            if *self.down.lock().map_err(|_| GuildShareError::Unavailable)? {
                return Err(GuildShareError::Unavailable);
            }
            let now = *self.now.lock().map_err(|_| GuildShareError::Unavailable)?;
            let mut rows = self.rows.lock().map_err(|_| GuildShareError::Unavailable)?;
            rows.retain(|_, row| row.kept_until > now);
            Ok((rows, now))
        }
    }

    fn held<'a>(rows: &'a mut BTreeMap<String, Row>, claimed: &GuildRun) -> Option<&'a mut Row> {
        rows.get_mut(claimed.share_id.as_str()).filter(|row| {
            row.record.claim == claimed.claim && row.record.ask_key == claimed.ask_key
        })
    }

    #[async_trait]
    impl GuildRunStore for InMemoryGuildRunStore {
        async fn open(&self, work: &GuildRunOpening) -> Result<bool, GuildShareError> {
            let (mut rows, now) = self.opened()?;
            if rows.contains_key(work.share_id.as_str()) {
                return Ok(false);
            }
            let record = GuildRun {
                share_id: work.share_id.clone(),
                guild_workspace_id: work.guild_workspace_id.clone(),
                agent_ref: work.agent_ref.clone(),
                work_item_id: work.work_item_id.clone(),
                ask_key: work.ask_key.clone(),
                phase: GuildRunPhase::Claiming,
                hold: None,
                question: None,
                values: None,
                ending: None,
                now,
                asked_at: now,
                taken_at: None,
                held_from: now,
                keep_due: None,
                attempts: 0,
                halted: false,
                claim: 0,
            };
            let row = Row {
                record,
                due_at: now,
                claimed_until: now,
                kept_until: now + RUN_KEPT_SECONDS,
            };
            rows.insert(work.share_id.to_string(), row);
            Ok(true)
        }

        async fn get(&self, share: &GuildShareId) -> Result<Option<GuildRun>, GuildShareError> {
            let (rows, _) = self.opened()?;
            Ok(rows.get(share.as_str()).map(|row| row.record.clone()))
        }

        async fn reserve_question(
            &self,
            run: &GuildRun,
            question: &GuildQuestion,
        ) -> Result<Option<GuildRun>, GuildShareError> {
            let (mut rows, now) = self.opened()?;
            let Some(row) = rows.get_mut(run.share_id.as_str()) else {
                return Ok(None);
            };
            let current = &mut row.record;
            if current.phase != GuildRunPhase::Held
                || current.hold != run.hold
                || current.ask_key != run.ask_key
                || current.question.is_some()
                || current.halted
                || now >= current.held_until()
            {
                return Ok(None);
            }
            current.now = now;
            current.claim += 1;
            current.question = Some(question.clone());
            row.claimed_until = now + RUN_CLAIM_SECONDS;
            row.kept_until = now + 2 * HOLD_SECONDS;
            Ok(Some(current.clone()))
        }

        async fn record_values(
            &self,
            run: &GuildRun,
            values: &GuildValues,
        ) -> Result<Option<GuildRun>, GuildShareError> {
            let (mut rows, now) = self.opened()?;
            let Some(row) = rows.get_mut(run.share_id.as_str()) else {
                return Ok(None);
            };
            let current = &mut row.record;
            let unfit = |run: &GuildRun| run.values.as_ref().map(|values| values.unfit);
            if current.phase != GuildRunPhase::Held
                || current.hold != run.hold
                || current.ask_key != run.ask_key
                || current.question.is_some()
                || current.halted
                || now >= current.held_until()
                || unfit(current) != unfit(run)
            {
                return Ok(None);
            }
            current.now = now;
            current.claim += 1;
            current.values = Some(values.clone());
            row.claimed_until = now + RUN_CLAIM_SECONDS;
            Ok(Some(current.clone()))
        }

        async fn claim(&self) -> Result<Option<GuildRun>, GuildShareError> {
            let (mut rows, now) = self.opened()?;
            let due = rows
                .values_mut()
                .filter(|row| row.due_at <= now && row.claimed_until <= now)
                .min_by_key(|row| row.due_at);
            let Some(row) = due else {
                return Ok(None);
            };
            row.claimed_until = now + RUN_CLAIM_SECONDS;
            row.record.claim += 1;
            row.record.now = now;
            if row.record.claim == 1 {
                // The work is asked for under this claim for the first time.
                row.record.asked_at = now;
                row.record.held_from = now;
            }
            Ok(Some(row.record.clone()))
        }

        async fn change(
            &self,
            claimed: &GuildRun,
            change: &GuildRunChange,
        ) -> Result<bool, GuildShareError> {
            let (mut rows, now) = self.opened()?;
            let Some(row) = held(&mut rows, claimed) else {
                return Ok(false);
            };
            let halted = row.record.halted;
            row.record = claimed.with(change);
            row.record.halted = halted;
            if row.record.question.is_some()
                || matches!(
                    row.record.ending.as_ref().map(|e| &e.end),
                    Some(GuildRunEnd::WaitingForAnswer { .. })
                )
            {
                row.kept_until = now + 2 * HOLD_SECONDS;
            } else if claimed.keeps(change) {
                row.kept_until = now + RUN_KEPT_SECONDS;
            }
            Ok(true)
        }

        async fn rest(
            &self,
            claimed: &GuildRun,
            again_in: Duration,
            unanswered: bool,
        ) -> Result<bool, GuildShareError> {
            let (mut rows, now) = self.opened()?;
            let Some(row) = held(&mut rows, claimed) else {
                return Ok(false);
            };
            row.claimed_until = now;
            row.due_at = now + again_in.as_secs();
            if unanswered {
                row.record.attempts = row.record.attempts.saturating_add(1);
            }
            Ok(true)
        }

        async fn close(&self, claimed: &GuildRun) -> Result<bool, GuildShareError> {
            let (mut rows, _) = self.opened()?;
            if held(&mut rows, claimed).is_none() {
                return Ok(false);
            }
            rows.remove(claimed.share_id.as_str());
            Ok(true)
        }

        async fn hasten(&self, run_id: &str) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.opened()?;
            let held = |row: &&mut Row| {
                row.record.phase == GuildRunPhase::Held
                    && row
                        .record
                        .hold
                        .as_ref()
                        .is_some_and(|hold| hold.run_id == run_id)
            };
            if let Some(row) = rows.values_mut().find(held) {
                row.due_at = row.due_at.min(now);
                row.record.keep_due = row.record.keep_due.map(|due| due.min(now));
            }
            Ok(())
        }

        async fn halt(&self, guild_workspace_id: &str) -> Result<(), GuildShareError> {
            let (mut rows, now) = self.opened()?;
            let held = |row: &&mut Row| {
                row.record.phase == GuildRunPhase::Held
                    && row.record.guild_workspace_id == guild_workspace_id
            };
            for row in rows.values_mut().filter(held) {
                row.record.halted = true;
                row.due_at = row.due_at.min(now);
            }
            Ok(())
        }
    }
}
