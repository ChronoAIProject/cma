//! The rounds that carry work a share took from its workspace: asking for
//! it, starting the Agent once the workspace gave it, telling the
//! workspace that it is still held, and telling it how it came out.
//!
//! Three things hold whatever fails and wherever a round stops. The Agent
//! is given nothing before the workspace gave the work. The workspace is
//! told no ending before the record of the Agent's work has settled. And
//! the work a workspace gave once starts one command, because that record
//! is kept under the workspace's own id for it.
//!
//! Every replica runs the rounds. A record is worked on under a claim, and
//! each step is decided from what is committed when the record is taken
//! up, so a round may stop after any step and any replica may go on.
//!
//! Once a workspace gave work, its record here stays until the record of
//! the Agent's work under the workspace's id has settled. Work that is
//! not to be started is recorded as refused there first. So nothing can
//! start it afterwards, and the share asks for no other work while a turn
//! of the old one may still run.
//!
//! A share that could not start work it was given takes none for a
//! while: see `GuildRoster::cool`. Work whose workspace was stopped is
//! stopped and given back: see `holding`.
use super::{
    desk::{GuildKeepAnswer, GuildScreen, GuildTakeAnswer, GuildWorkDesk},
    events::work_event_text,
    launches::GuildWorkLaunches,
    roster::GuildRoster,
    runs::{
        GuildRun, GuildRunChange, GuildRunHold, GuildRunOpening, GuildRunPhase, GuildRunStore,
        HOLD_SECONDS,
    },
    task::GuildTask,
    turns::GuildTurns,
    waits::GuildAccessWaits,
};
use crate::guild_shares::{
    launch::{
        refusal, GuildLaunchOutcome, GuildLaunchReadiness, GuildLaunchStartError, ROUND_ROWS,
    },
    GuildShareError, GuildShareId,
};
use std::{future::Future, sync::Arc, time::Duration};

#[path = "runner_ending.rs"]
mod ending;
#[path = "runner_finishing.rs"]
mod finishing;
#[path = "runner_holding.rs"]
mod holding;
#[path = "questions.rs"]
pub(super) mod questions;
#[path = "runner_waiting.rs"]
mod waiting;
use waiting::still_waits;

/// Time between two looks at work that is held.
const PAUSE: Duration = Duration::from_secs(5);
/// How long work the workspace gave may wait to be put to the Agent.
const ADMIT_SECONDS: u64 = 120;
/// The longest wait before the workspace is tried again unasked.
const LONGEST_RETRY_SECONDS: u64 = 60;
/// How long before the workspace stops waiting work is stopped when the
/// workspace could not be told that it is still held. A stop takes a
/// while to reach a turn, and nothing may still be done for the work by
/// the time the workspace gives it to someone else.
const STOP_AHEAD_SECONDS: u64 = 30;
/// What the workspace is told of work that waits for its turn, and of
/// work the Agent is doing.
const QUEUED: &str = "queued";
const WORKING: &str = "working";

/// What one round met. A round that met nothing looked for one record
/// that was due.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuildRunRound {
    /// Records taken up.
    pub attended: usize,
    /// Work a workspace gave.
    pub taken: usize,
    /// Work put to its Agent.
    pub started: usize,
    /// Records done with.
    pub closed: usize,
    /// Left as it was for a later round: a step failed here, or a
    /// workspace did not answer.
    pub deferred: usize,
}

/// What came of an offer of work to a share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildOffered {
    /// The rounds ask the workspace for the work.
    Asking,
    /// The share holds work already, or is asking for some.
    Occupied,
    /// The share takes no work as things stand, for the reason `admit_run`
    /// would record. Nothing is asked for.
    Refused(&'static str),
}

/// What is done with a record once it has been attended.
enum Next {
    /// It is looked at again after this long.
    Rest(Duration),
    /// The workspace gave no answer. It is tried again when it said, or
    /// later each time.
    Unanswered(Option<Duration>),
    /// Nothing more is to be done for the work.
    Close(&'static str),
}

// formal: no decision — Record the supplied operation and outcome labels in the fixed metric.
fn count(step: &'static str, outcome: &'static str) {
    metrics::counter!("cma_guild_runs_total", "step" => step, "outcome" => outcome).increment(1);
}

fn key() -> String {
    format!("cma-{}", uuid::Uuid::new_v4().simple())
}

/// The last moment to tell the workspace that work is still held. Work
/// the Agent may be doing is stopped ahead of the end of the workspace's
/// wait if the workspace was not told by then. Work that only has its
/// ending left to tell has nothing to stop, and has all of the wait.
fn last_moment(run: &GuildRun) -> u64 {
    match run.phase {
        GuildRunPhase::Held => run.held_until().saturating_sub(STOP_AHEAD_SECONDS),
        _ => run.held_until(),
    }
}

/// How long to leave a workspace that did not answer. A wait it asked for
/// is kept, except that work it still waits for is tried once more
/// shortly before the last moment to tell it, and looked at again then.
fn again(run: &GuildRun, asked: Option<Duration>) -> Duration {
    let doubled = PAUSE.as_secs() << run.attempts.min(4);
    let wait = asked.map_or(doubled.min(LONGEST_RETRY_SECONDS), |asked| asked.as_secs());
    let left = last_moment(run).saturating_sub(run.now);
    Duration::from_secs(crate::rules::guild_retry_window(
        wait,
        left,
        run.keep_due.is_some(),
    ))
}

pub struct GuildRunner {
    rows: Arc<dyn GuildRunStore>,
    desk: Arc<dyn GuildWorkDesk>,
    launches: Arc<dyn GuildWorkLaunches>,
    turns: Arc<dyn GuildTurns>,
    screen: Arc<dyn GuildScreen>,
    roster: Arc<dyn GuildRoster>,
    access: GuildAccessWaits,
}

impl GuildRunner {
    // formal: no decision — Store the supplied fields and service references.
    pub fn new(
        rows: Arc<dyn GuildRunStore>,
        desk: Arc<dyn GuildWorkDesk>,
        launches: Arc<dyn GuildWorkLaunches>,
        turns: Arc<dyn GuildTurns>,
        screen: Arc<dyn GuildScreen>,
        roster: Arc<dyn GuildRoster>,
        access: GuildAccessWaits,
    ) -> Self {
        Self {
            rows,
            desk,
            launches,
            turns,
            screen,
            roster,
            access,
        }
    }

    /// Rounds until `shutdown` resolves, `pause` apart. Trouble is logged
    /// when it changes, not every round. Nothing is given up on the way
    /// out: the records stay, and another replica goes on with them.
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
                    "guild work left records for a later round"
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

    /// Takes up an offer of `work_item_id` to the share listed as
    /// `agent_ref`. Nothing is asked of the workspace here, and nothing is
    /// recorded for work the share would not start at once: an error is
    /// the reason to come back later that the launch service's `ready`
    /// gives.
    pub async fn offer(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
        agent_ref: &str,
        work_item_id: &str,
    ) -> Result<GuildOffered, GuildLaunchStartError> {
        if !(work_event_text(agent_ref) && work_event_text(work_item_id)) {
            return Err(GuildLaunchStartError::Invalid("invalid work id"));
        }
        let ready = self.launches.ready(share_id, guild_workspace_id).await?;
        if let GuildLaunchReadiness::Refused(code) = ready {
            return Ok(GuildOffered::Refused(code));
        }
        let opening = GuildRunOpening {
            share_id: share_id.clone(),
            guild_workspace_id: guild_workspace_id.to_owned(),
            agent_ref: agent_ref.to_owned(),
            work_item_id: work_item_id.to_owned(),
            ask_key: key(),
        };
        if self.rows.open(&opening).await? {
            count("offered", "asking");
            Ok(GuildOffered::Asking)
        } else {
            Ok(GuildOffered::Occupied)
        }
    }

    /// The records that are due, at most `ROUND_ROWS`, and then as many
    /// of the works that wait for access.
    pub async fn round(&self) -> GuildRunRound {
        let mut round = GuildRunRound::default();
        for _ in 0..ROUND_ROWS {
            let claimed = match self.rows.claim().await {
                Ok(Some(claimed)) => claimed,
                Ok(None) => break,
                Err(_) => {
                    round.deferred += 1;
                    break;
                }
            };
            round.attended += 1;
            match self.attend(&claimed, &mut round).await {
                Ok(true) => {}
                // One record that cannot be gone on with now does not
                // hold up those after it.
                Ok(false) => round.deferred += 1,
                // Not even that could be written down. The records are
                // out of reach, and the round is over.
                Err(_) => {
                    round.deferred += 1;
                    break;
                }
            }
        }
        self.look_at_waits(&mut round).await;
        round
    }

    /// One step for a record that was taken up. `false` when the step
    /// failed and the record was left as it is for a later round. An
    /// error when the records themselves could not be written.
    async fn attend(
        &self,
        run: &GuildRun,
        round: &mut GuildRunRound,
    ) -> Result<bool, GuildShareError> {
        let next = match run.phase {
            GuildRunPhase::Claiming => self.ask(run, round).await,
            GuildRunPhase::Held => self.carry(run, round).await,
            GuildRunPhase::Lost => self.lost(run).await,
            GuildRunPhase::Finishing => self.finish(run.clone(), None).await,
        };
        match next {
            Ok(Next::Rest(wait)) => {
                self.rows.rest(run, wait, false).await?;
            }
            Ok(Next::Unanswered(asked)) => {
                round.deferred += 1;
                self.rows.rest(run, again(run, asked), true).await?;
            }
            Ok(Next::Close(why)) => {
                if self.rows.close(run).await? {
                    round.closed += 1;
                    count("closed", why);
                    self.freed(run).await;
                }
            }
            Err(_) => {
                // The claim is given up so that the record is not left
                // alone for as long as a claim lasts.
                self.rows.rest(run, PAUSE, false).await?;
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Writes `change` under the record's claim, and gives the record as
    /// it then stands. A claim that no longer stands is an error: another
    /// replica has taken the record up, and goes on from what it reads.
    async fn changed(
        &self,
        run: &GuildRun,
        change: GuildRunChange,
    ) -> Result<GuildRun, GuildShareError> {
        if self.rows.change(run, &change).await? {
            Ok(run.with(&change))
        } else {
            Err(GuildShareError::Unavailable)
        }
    }

    async fn outcome(
        &self,
        run: &GuildRun,
        hold: &GuildRunHold,
    ) -> Result<Option<GuildLaunchOutcome>, GuildShareError> {
        let outcome = self.launches.outcome(&run.share_id, &hold.run_id).await;
        outcome.map_err(|_| GuildShareError::Unavailable)
    }

    /// Asks the workspace for the work, under the key the record holds.
    async fn ask(
        &self,
        run: &GuildRun,
        round: &mut GuildRunRound,
    ) -> Result<Next, GuildShareError> {
        if run.now >= run.asked_at + HOLD_SECONDS {
            // Asked for this long and not answered, the work is given
            // up. Nothing was started for it. Had the first asking
            // arrived, the workspace would have stopped waiting by now.
            // If only a later one did, it counts the work as held for up
            // to one more wait from then, and only after that gives it
            // to someone else.
            return Ok(Next::Close("unanswered"));
        }
        match self.desk.take(run).await {
            // Nothing can be recorded under such an id, so nothing can be
            // started under it either.
            GuildTakeAnswer::Taken { hold, .. } if !work_event_text(&hold.run_id) => {
                Ok(Next::Close("unreadable"))
            }
            GuildTakeAnswer::Taken { hold, task } => {
                let run = self.changed(run, GuildRunChange::Taken(hold)).await?;
                round.taken += 1;
                count("taken", "taken");
                self.start(run, Some(*task), round).await
            }
            GuildTakeAnswer::Refused(why) => Ok(Next::Close(why.as_str())),
            GuildTakeAnswer::Later(wait) => Ok(Next::Unanswered(wait)),
        }
    }

    /// Goes on with work the workspace gave, from what is recorded of it
    /// under the workspace's id for it.
    async fn carry(
        &self,
        run: &GuildRun,
        round: &mut GuildRunRound,
    ) -> Result<Next, GuildShareError> {
        let Some(hold) = run.hold.clone() else {
            return Ok(Next::Close("unreadable"));
        };
        match self.outcome(run, &hold).await? {
            // Work of a stopped workspace is not started.
            None if run.question.is_some() => self.gone(run).await,
            None if run.halted => self.decline(run, &hold, refusal::NOT_TAKEN).await,
            None => self.start(run.clone(), None, round).await,
            Some(_)
                if matches!(
                    run.question.as_ref().map(|q| &q.state),
                    Some(super::GuildQuestionState::Over)
                ) =>
            {
                self.gone(run).await
            }
            Some(outcome) if outcome.record.state.open() && run.halted => {
                self.halt(run, &hold, &outcome).await
            }
            Some(outcome) if outcome.record.state.open() => self.watch(run, &hold, &outcome).await,
            Some(outcome) => {
                let concluded = self.conclude(run, outcome).await;
                if concluded.is_err() && run.question.is_none() {
                    // The ending could not be decided now. The workspace
                    // goes on hearing that the work is held meanwhile, or
                    // it would give it to someone else before it is told.
                    self.holding(run, WORKING, Next::Rest(PAUSE)).await?;
                }
                concluded
            }
        }
    }

    /// Puts the work to the Agent. `task` is what the workspace said the
    /// work is when it gave it. Taken up again with nothing started, the
    /// workspace is asked once more under the same key, and says the same.
    async fn start(
        &self,
        mut run: GuildRun,
        task: Option<GuildTask>,
        round: &mut GuildRunRound,
    ) -> Result<Next, GuildShareError> {
        let Some(hold) = run.hold.clone() else {
            return Ok(Next::Close("unreadable"));
        };
        if run.now >= run.taken_at.unwrap_or(run.asked_at) + ADMIT_SECONDS {
            return self.decline(&run, &hold, refusal::NOT_TAKEN).await;
        }
        let task = match task {
            Some(task) => task,
            None => match self.desk.take(&run).await {
                GuildTakeAnswer::Taken { hold: same, task } if same == hold => *task,
                // The workspace no longer gives this work under this
                // asking. Whatever it gives instead is not what was
                // written down, and is not started.
                GuildTakeAnswer::Taken { .. } | GuildTakeAnswer::Refused(_) => {
                    return self.gone(&run).await;
                }
                GuildTakeAnswer::Later(wait) => {
                    return self.holding(&run, QUEUED, Next::Unanswered(wait)).await;
                }
            },
        };
        // Given again, the work is not started while it still waits: by
        // this side's own record of the wait, and by its open question.
        // Where waiting is off, that record is read only for work that the
        // workspace says has waited, and other work does not depend on it.
        let share = &run.share_id;
        let waits = self.access.begin || !task.waited_for.is_empty();
        let earlier: &[String] = if waits { &task.earlier } else { &[] };
        let Ok(wait) = self.access.waits.of(share, earlier).await else {
            return self.holding(&run, QUEUED, Next::Unanswered(None)).await;
        };
        let requests: &[String] = wait.as_ref().map_or(&[], |wait| &wait.work.requests);
        let Ok(asked) = self.access.requests.standing(share, requests).await else {
            return self.holding(&run, QUEUED, Next::Unanswered(None)).await;
        };
        if let Some(end) = still_waits(&task, wait.as_ref(), &asked) {
            return self.decided(&run, end, None).await;
        }
        if run.now + HOLD_SECONDS / 3 > run.held_until() {
            // The Agent is not started on work the workspace may stop
            // waiting for before it hears of it again.
            match self.desk.keep(&run, QUEUED).await {
                GuildKeepAnswer::Kept => run = self.changed(&run, GuildRunChange::Kept).await?,
                GuildKeepAnswer::Over => return self.gone(&run).await,
                GuildKeepAnswer::Later(wait) => return Ok(Next::Unanswered(wait)),
            }
        }
        if self.access.begin && !run.can_wait {
            run = self.changed(&run, GuildRunChange::CanWait).await?;
        }
        let Ok(access) = self.answered(&run, &task).await else {
            return self.holding(&run, QUEUED, Next::Unanswered(None)).await;
        };
        let workspace = run.guild_workspace_id.as_str();
        let text = task.for_turn(Some(&run.question_reference()), &access);
        let admitted = self
            .launches
            .admit_run(&run.share_id, workspace, &hold.run_id, &text);
        match admitted.await {
            Ok(record) => {
                if record.state.open() {
                    round.started += 1;
                    count("started", "started");
                }
                Ok(Next::Rest(Duration::ZERO))
            }
            // The key has its answer already, and the record is read.
            Err(GuildLaunchStartError::KeyConflict) => Ok(Next::Rest(PAUSE)),
            Err(GuildLaunchStartError::Invalid(_)) => {
                self.decline(&run, &hold, refusal::TASK_REJECTED).await
            }
            Err(
                GuildLaunchStartError::DailyLimitReached { .. }
                | GuildLaunchStartError::Disabled
                | GuildLaunchStartError::LimitsUnconfigured
                | GuildLaunchStartError::ShareNotFound,
            ) => self.decline(&run, &hold, refusal::NOT_TAKEN).await,
            // Not known yet. The work stays held, and is tried again
            // later each time.
            Err(_) => self.holding(&run, QUEUED, Next::Unanswered(None)).await,
        }
    }

    /// Records that the work is not to be started, so that nothing can
    /// start it afterwards, before the workspace is told anything. The
    /// ending is then decided from that record like any other.
    async fn decline(
        &self,
        run: &GuildRun,
        hold: &GuildRunHold,
        code: &'static str,
    ) -> Result<Next, GuildShareError> {
        let declined = self.launches.decline(&run.share_id, &hold.run_id, code);
        match declined.await {
            Ok(_) => Ok(Next::Rest(Duration::ZERO)),
            Err(GuildLaunchStartError::ShareNotFound) => {
                // No record can stand for work of a share that is gone,
                // and nothing can start it.
                let end = ending::not_started();
                self.decided(run, end, None).await
            }
            Err(_) => self.holding(run, QUEUED, Next::Rest(PAUSE)).await,
        }
    }
}

#[cfg(test)]
#[path = "runner_tests.rs"]
mod tests;
