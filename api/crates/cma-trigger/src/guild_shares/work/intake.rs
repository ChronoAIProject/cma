//! The rounds that bring work in: what a workspace said has changed is
//! acted on, and each workspace is asked now and then what work it has
//! open for this service's Agents.
//!
//! What a workspace says is only ever a reason to look. It may arrive
//! late, twice, or not at all, and nothing is decided from it: whether
//! work is still held, whether a workspace is stopped and how an Agent
//! stands there are asked of the workspace by whoever acts on them. So
//! each event is safe to act on again, and one that is lost is made up
//! for by the look at the workspace's open work.
//!
//! Both ways of finding work end in the same offer to a share, which
//! asks nothing of the workspace and records work only for a share that
//! would start it now.
use super::{
    desk::GuildWorkDesk,
    events::{GuildWorkChange, GuildWorkEventHeld, GuildWorkEventQueue},
    roster::{GuildListed, GuildRoster},
    runner::{GuildOffered, GuildRunner},
    runs::GuildRunStore,
};
use crate::guild_shares::{
    launch::{GuildLaunchStartError, ROUND_ROWS},
    GuildShareError, GuildShareId,
};
use async_trait::async_trait;
use std::{
    collections::BTreeSet,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

/// Time between two looks for a workspace whose open work is due.
const SWEEP_PAUSE: Duration = Duration::from_secs(30);
/// Pages of a workspace's open work read in one look.
const SWEEP_PAGES: usize = 5;
/// How soon an event is acted on again when what it needs was out of
/// reach, or no share could take the work it offers yet. Twice as long
/// each time, and never longer than the longest.
const FIRST_RETRY_SECONDS: u64 = 30;
const LONGEST_RETRY_SECONDS: u64 = 300;

/// What one round met.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuildIntakeRound {
    /// Events taken up.
    pub attended: usize,
    /// Work a share set out to ask its workspace for.
    pub offered: usize,
    /// Workspaces whose open work was looked for.
    pub swept: usize,
    /// Left for a later round: something was out of reach.
    pub deferred: usize,
}

/// Where an offer of work to a share is taken up.
#[async_trait]
pub trait GuildWorkTaker: Send + Sync {
    /// As `GuildRunner::offer`.
    async fn offer(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
        agent_ref: &str,
        work_item_id: &str,
    ) -> Result<GuildOffered, GuildLaunchStartError>;
}

#[async_trait]
impl GuildWorkTaker for GuildRunner {
    async fn offer(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
        agent_ref: &str,
        work_item_id: &str,
    ) -> Result<GuildOffered, GuildLaunchStartError> {
        GuildRunner::offer(self, share_id, guild_workspace_id, agent_ref, work_item_id).await
    }
}

/// What came of offering one piece of work to the shares it is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    /// A share asks its workspace for it.
    Taken,
    /// No share takes it as things stand. Should one be able to later,
    /// the workspace's open work is looked for then.
    Nobody,
    /// A share may take it shortly: its Agent is at other work, or what
    /// decides was out of reach.
    Later,
}

pub struct GuildWorkIntake {
    events: Arc<dyn GuildWorkEventQueue>,
    roster: Arc<dyn GuildRoster>,
    runs: Arc<dyn GuildRunStore>,
    desk: Arc<dyn GuildWorkDesk>,
    taker: Arc<dyn GuildWorkTaker>,
    /// When this replica last looked for a workspace that is due.
    swept_at: Mutex<Option<Instant>>,
}

fn retry(attempts: u32) -> Duration {
    let doubled = FIRST_RETRY_SECONDS << attempts.min(8);
    Duration::from_secs(doubled.min(LONGEST_RETRY_SECONDS))
}

impl GuildWorkIntake {
    // formal: no decision — Store the supplied fields and service references.
    pub fn new(
        events: Arc<dyn GuildWorkEventQueue>,
        roster: Arc<dyn GuildRoster>,
        runs: Arc<dyn GuildRunStore>,
        desk: Arc<dyn GuildWorkDesk>,
        taker: Arc<dyn GuildWorkTaker>,
    ) -> Self {
        Self {
            events,
            roster,
            runs,
            desk,
            taker,
            swept_at: Mutex::default(),
        }
    }

    /// Rounds until `shutdown` resolves, `pause` apart. Trouble is logged
    /// when it changes, not every round.
    pub async fn run(&self, pause: Duration, shutdown: impl Future<Output = ()>) {
        tokio::pin!(shutdown);
        let mut reported = 0;
        loop {
            let round = tokio::select! {
                biased;
                () = &mut shutdown => return,
                round = self.round() => round,
            };
            if round.deferred != reported && round.deferred != 0 {
                tracing::warn!(
                    parent: None,
                    deferred = round.deferred,
                    "guild work intake left something for a later round"
                );
            }
            reported = round.deferred;
            tokio::select! {
                biased;
                () = &mut shutdown => return,
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// The events that are due, at most `ROUND_ROWS`, and then one
    /// workspace's open work when it is time to look for one.
    pub async fn round(&self) -> GuildIntakeRound {
        let mut round = GuildIntakeRound::default();
        for _ in 0..ROUND_ROWS {
            let held = match self.events.claim().await {
                Ok(Some(held)) => held,
                Ok(None) => break,
                Err(_) => {
                    round.deferred += 1;
                    break;
                }
            };
            round.attended += 1;
            let settled = match self.act(&held, &mut round).await {
                Ok(true) => self.events.done(&held).await,
                Ok(false) => self.events.rest(&held, retry(held.attempts)).await,
                Err(_) => {
                    round.deferred += 1;
                    self.events.rest(&held, retry(held.attempts)).await
                }
            };
            if settled.is_err() {
                round.deferred += 1;
                break;
            }
        }
        if self.sweep_due() && self.sweep(&mut round).await.is_err() {
            round.deferred += 1;
        }
        round
    }

    /// Acts on one event. `false` when it is to be acted on again later.
    async fn act(
        &self,
        held: &GuildWorkEventHeld,
        round: &mut GuildIntakeRound,
    ) -> Result<bool, GuildShareError> {
        let workspace = held.event.guild_workspace_id.as_str();
        let kind = held.event.change.kind();
        let outcome = match &held.event.change {
            GuildWorkChange::WorkOffered {
                work_item_id,
                candidates,
            } => {
                let listed = self.roster.listed(workspace).await?;
                let mut asked = BTreeSet::new();
                let placed = self.place(workspace, work_item_id, candidates, &listed, &mut asked);
                match placed.await? {
                    Placed::Taken => {
                        round.offered += 1;
                        "taken"
                    }
                    Placed::Nobody => "nobody",
                    Placed::Later => {
                        count(kind, "later");
                        return Ok(false);
                    }
                }
            }
            // The workspace is asked at once whether it still counts the
            // work as held, and its answer decides. A record that is past
            // holding the work, as one waiting for work that came of it
            // is, has nothing to ask.
            GuildWorkChange::RunEnded { run_id, .. } => {
                self.runs.hasten(run_id).await?;
                "hastened"
            }
            GuildWorkChange::AgentChanged { agent_id } => {
                self.roster.question(workspace, agent_id).await?;
                "questioned"
            }
            GuildWorkChange::ConnectionChanged => {
                self.roster.recheck(workspace, true).await?;
                "rechecked"
            }
            // Whether the workspace is stopped is asked, not read from
            // the event: a stop may have been lifted since.
            GuildWorkChange::WorkspaceStopChanged { .. } => {
                match self.desk.stopped(workspace).await {
                    Some(true) => {
                        self.runs.halt(workspace).await?;
                        "halted"
                    }
                    Some(false) => {
                        self.roster.recheck(workspace, false).await?;
                        "rechecked"
                    }
                    None => {
                        count(kind, "later");
                        return Ok(false);
                    }
                }
            }
        };
        count(kind, outcome);
        Ok(true)
    }

    /// Offers `work_item_id` to the listed shares among `candidates`,
    /// one after another, until one takes it. A share is asked once in
    /// one look: those in `asked` are passed over, and each share asked
    /// here joins them.
    async fn place(
        &self,
        workspace: &str,
        work_item_id: &str,
        candidates: &[String],
        listed: &[GuildListed],
        asked: &mut BTreeSet<GuildShareId>,
    ) -> Result<Placed, GuildShareError> {
        let mut placed = Placed::Nobody;
        for share in listed {
            // A share that waits after work it could not start is told
            // as taking none. An offer that crossed that is let pass.
            if share.cooling || !candidates.contains(&share.agent_ref) {
                continue;
            }
            if !asked.insert(share.share_id.clone()) {
                continue;
            }
            let offer =
                self.taker
                    .offer(&share.share_id, workspace, &share.agent_ref, work_item_id);
            match offer.await {
                Ok(GuildOffered::Asking) => return Ok(Placed::Taken),
                // It holds other work. The workspace's open work is
                // looked for once it has given that up.
                Ok(GuildOffered::Occupied) => {}
                // It takes no work as things stand, and its listing
                // should say so. What the workspace is told of it is
                // worked out anew.
                Ok(GuildOffered::Refused(_))
                | Err(
                    GuildLaunchStartError::DailyLimitReached { .. }
                    | GuildLaunchStartError::Disabled
                    | GuildLaunchStartError::LimitsUnconfigured
                    | GuildLaunchStartError::ShareNotFound,
                ) => self.roster.hasten(&share.share_id).await?,
                // Nothing of this share can be given to the workspace.
                Err(GuildLaunchStartError::Invalid(_) | GuildLaunchStartError::KeyConflict) => {}
                Err(_) => placed = Placed::Later,
            }
        }
        Ok(placed)
    }

    fn sweep_due(&self) -> bool {
        let Ok(mut last) = self.swept_at.lock() else {
            return false;
        };
        if last.is_some_and(|at| at.elapsed() < SWEEP_PAUSE) {
            return false;
        }
        *last = Some(Instant::now());
        true
    }

    /// Asks one workspace that is due what work it has open for this
    /// service's Agents, and offers each to the shares it is for. A
    /// workspace that does not say is asked again when the claim on it
    /// has run out.
    async fn sweep(&self, round: &mut GuildIntakeRound) -> Result<(), GuildShareError> {
        let Some(workspace) = self.roster.sweep().await? else {
            return Ok(());
        };
        let listed = self.roster.listed(&workspace).await?;
        let free = |asked: &BTreeSet<GuildShareId>| {
            listed
                .iter()
                .any(|share| !share.cooling && !asked.contains(&share.share_id))
        };
        let mut asked = BTreeSet::new();
        let mut after: Option<String> = None;
        for _ in 0..SWEEP_PAGES {
            if !free(&asked) {
                break;
            }
            let Some(page) = self.desk.open_work(&workspace, after.as_deref()).await else {
                count("sweep", "unanswered");
                return Err(GuildShareError::Unavailable);
            };
            for (work_item_id, candidates) in &page.items {
                let placed = self.place(&workspace, work_item_id, candidates, &listed, &mut asked);
                if placed.await? == Placed::Taken {
                    round.offered += 1;
                }
            }
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        self.roster.swept(&workspace).await?;
        round.swept += 1;
        count("sweep", "swept");
        Ok(())
    }
}

// formal: no decision — Record the supplied operation and outcome labels in the fixed metric.
fn count(change: &'static str, outcome: &'static str) {
    metrics::counter!("cma_guild_intake_total", "change" => change, "outcome" => outcome)
        .increment(1);
}

#[cfg(test)]
#[path = "intake_tests.rs"]
mod tests;
