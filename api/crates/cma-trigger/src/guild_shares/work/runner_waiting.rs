//! Letting work wait while its Agent's owner has not answered a request
//! for access, and letting it go on once they have.
//!
//! The Agent ends its turn after it asked, so the turn's last words are
//! no result. The workspace is told to wait instead. The wait is written
//! down first: whatever fails after that, the work goes on when there is
//! an answer, or when the longest wait is over.
use super::{count, ending, GuildRunRound, GuildRunner, Next, PAUSE};
use crate::{
    guild_shares::{
        launch::{
            GuildLaunchFinish, GuildLaunchOutcome, GuildLaunchStartError, GuildLaunchUseState,
            ROUND_ROWS,
        },
        work::{
            runs::{GuildRun, GuildRunEnd},
            task::GuildTask,
            task_parts::clipped,
            waits::{
                GuildAccessAsked, GuildAccessStanding, GuildResumeAnswer, GuildWait,
                GuildWaitOpening, MAX_WAITED_REQUESTS,
            },
        },
        GuildShareError,
    },
    rules::{guild_access_step, GuildAccessStep},
};
use std::time::Duration;

/// Time between two looks at an answer that is waited for.
const LOOK_AGAIN: Duration = Duration::from_secs(10);
/// Time until a workspace that takes nothing now is told again.
const TURNED_AWAY: Duration = Duration::from_secs(300);
/// The most that is said of the services of one request, in bytes.
const SERVICES_BYTES: usize = 512;

impl GuildRunner {
    /// The requests of a turn that finished by itself, when the Agent is
    /// still owed an answer to one of them. Empty when it is not.
    pub(super) async fn unanswered(
        &self,
        outcome: &GuildLaunchOutcome,
    ) -> Result<Vec<GuildAccessAsked>, GuildShareError> {
        if outcome.record.state != GuildLaunchUseState::Ended
            || outcome.finish != Some(GuildLaunchFinish::Completed)
        {
            return Ok(Vec::new());
        }
        let asked = self.access.requests.asked(&outcome.record).await?;
        let undecided = asked.iter().any(GuildAccessAsked::open);
        let untold = asked.iter().any(|one| !one.open() && !one.told);
        Ok(match guild_access_step(false, undecided, untold, false) {
            GuildAccessStep::Wait => asked,
            GuildAccessStep::Finish | GuildAccessStep::Resume => Vec::new(),
        })
    }

    /// How work is given up whose Agent is owed an answer about access.
    /// `None` when it is owed none, and the turn decides the ending.
    pub(super) async fn waits_for_access(
        &self,
        run: &GuildRun,
        outcome: &GuildLaunchOutcome,
    ) -> Result<Option<GuildRunEnd>, GuildShareError> {
        let mut asked = self.unanswered(outcome).await?;
        let Some(hold) = run.hold.as_ref().filter(|_| !asked.is_empty()) else {
            return Ok(None);
        };
        // Nobody would take the work up again for this Agent.
        let ended = match (run.halted, outcome.grant_ended) {
            (true, _) => Some(ending::WORKSPACE_STOPPED),
            (false, true) => Some(ending::GRANT_ENDED),
            (false, false) => None,
        };
        if let Some(why) = ended {
            let why = why.to_owned();
            return Ok(Some(GuildRunEnd::GivenBack { why, counts: false }));
        }
        // The ones without an answer first: they are what is waited for.
        asked.sort_by_key(|one| !one.open());
        asked.truncate(MAX_WAITED_REQUESTS);
        let requests: Vec<String> = asked.into_iter().map(|one| one.id).collect();
        let work = GuildWaitOpening {
            share_id: run.share_id.clone(),
            guild_workspace_id: run.guild_workspace_id.clone(),
            agent_ref: run.agent_ref.clone(),
            work_item_id: run.work_item_id.clone(),
            run_id: hold.run_id.clone(),
            requests: requests.clone(),
        };
        self.access.waits.open(&work).await?;
        count("held", "access");
        Ok(Some(GuildRunEnd::WaitingForAccess { requests }))
    }

    /// What became of the access that the work last waited for, in this
    /// service's own words. Empty for work that waited for none.
    pub(super) async fn answered(
        &self,
        run: &GuildRun,
        task: &GuildTask,
    ) -> Result<String, GuildShareError> {
        if task.waited_for.is_empty() {
            return Ok(String::new());
        }
        let requests = self
            .access
            .requests
            .standing(&run.share_id, &task.waited_for);
        Ok(told(&requests.await?))
    }

    /// The works waiting for access that are due, at most `ROUND_ROWS`.
    pub(super) async fn look_at_waits(&self, round: &mut GuildRunRound) {
        for _ in 0..ROUND_ROWS {
            let wait = match self.access.waits.claim().await {
                Ok(Some(wait)) => wait,
                Ok(None) => return,
                Err(_) => {
                    round.deferred += 1;
                    return;
                }
            };
            let written = match self.look_at(&wait).await {
                Ok(Look::Again(pause)) => self.access.waits.rest(&wait, pause, false).await,
                Ok(Look::TurnedAway) => self.access.waits.rest(&wait, TURNED_AWAY, true).await,
                Ok(Look::Done(why)) => {
                    count("waited", why);
                    round.closed += 1;
                    self.access.waits.close(&wait).await
                }
                Err(_) => {
                    round.deferred += 1;
                    self.access.waits.rest(&wait, PAUSE, false).await
                }
            };
            if written.is_err() {
                round.deferred += 1;
                return;
            }
        }
    }

    async fn look_at(&self, wait: &GuildWait) -> Result<Look, GuildShareError> {
        let work = &wait.work;
        let requests = self
            .access
            .requests
            .standing(&work.share_id, &work.requests);
        let requests = requests.await?;
        let undecided = requests.iter().any(GuildAccessAsked::open);
        let expired = requests
            .iter()
            .any(|one| one.standing == GuildAccessStanding::Expired);
        let ended = match self.launches.outcome(&work.share_id, &work.run_id).await {
            Ok(outcome) => outcome.is_none_or(|outcome| outcome.grant_ended),
            Err(GuildLaunchStartError::ShareNotFound) => true,
            Err(_) => return Err(GuildShareError::Unavailable),
        };
        match guild_access_step(true, undecided, false, ended || wait.now >= wait.until) {
            GuildAccessStep::Wait => return Ok(Look::Again(LOOK_AGAIN)),
            GuildAccessStep::Resume | GuildAccessStep::Finish => {}
        }
        let word = match (ended, undecided || expired) {
            (true, _) => ending::GRANT_ENDED,
            (false, true) => ending::ACCESS_UNANSWERED,
            (false, false) => ending::ACCESS_ANSWERED,
        };
        Ok(
            match self.desk.resume(wait, word, ending::said(word)).await {
                GuildResumeAnswer::Resumed => Look::Done(word),
                GuildResumeAnswer::Over => Look::Done("over"),
                GuildResumeAnswer::NotNow => Look::TurnedAway,
                GuildResumeAnswer::Later(asked) => Look::Again(asked.unwrap_or(LOOK_AGAIN)),
            },
        )
    }
}

/// What a look at work that waits came to.
enum Look {
    Again(Duration),
    TurnedAway,
    Done(&'static str),
}

/// What the Agent is told of its requests, below the line that names its
/// turn and above what the workspace wrote.
fn told(asked: &[GuildAccessAsked]) -> String {
    let mut told = String::new();
    for one in asked {
        let services = clipped(&one.services.join(", "), SERVICES_BYTES);
        let became = match one.standing {
            GuildAccessStanding::Granted => "was approved and is ready. Use it now.",
            GuildAccessStanding::Denied => {
                "was denied by its owner. Do not ask for it again. Do the task without it, or say \
                 in your reply what you could not do and why."
            }
            GuildAccessStanding::Failed => {
                "was approved and could not be set up. Do the task without it, or say in your \
                 reply what you could not do and why."
            }
            GuildAccessStanding::Expired | GuildAccessStanding::Open => {
                "has no answer from its owner. Do the task without it, or say in your reply what \
                 you could not do and why."
            }
        };
        told.push_str(&format!(
            "\nThe access this Agent asked for on this task ({services}) {became}"
        ));
    }
    told
}
