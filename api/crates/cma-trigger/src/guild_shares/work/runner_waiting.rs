//! Letting work wait while its Agent's owner has not answered a request
//! for access, and letting it go on once they have.
//!
//! The Agent ends its turn after it asked, so the turn's last words are
//! no result. The workspace is told to wait instead. That it waits is
//! decided and written down first, and the wait itself before each time
//! the workspace is told: whatever fails after that, the work goes on
//! when there is an answer, or when the longest wait is over.
use super::{count, ending, GuildRunRound, GuildRunner, PAUSE};
use crate::{
    guild_shares::{
        launch::{
            GuildLaunchFinish, GuildLaunchOutcome, GuildLaunchReadiness, GuildLaunchStartError,
            GuildLaunchUseState, ROUND_ROWS,
        },
        work::{
            runs::{GuildRun, GuildRunEnd},
            task::GuildTask,
            task_parts::clipped,
            waits::{
                GuildAccessAsked, GuildAccessStanding, GuildResumeAnswer, GuildWait,
                GuildWaitOpening, ACCESS_WAIT_SECONDS, MAX_WAITED_REQUESTS,
            },
        },
        GuildShareError,
    },
    rules::{
        guild_access_settled, guild_access_step, guild_access_until, guild_ticket_need,
        guild_ticket_wait, GuildAccessStep, GuildAccessWait, GuildResumeStanding, GuildTicketNeed,
    },
};
use std::time::Duration;

/// Time between two looks at an answer that is waited for.
const LOOK_AGAIN: Duration = Duration::from_secs(10);
/// Time until a workspace that is stopped is told again.
const STOPPED: Duration = Duration::from_secs(300);
/// The same for one that turned the telling away.
const REFUSED: Duration = Duration::from_secs(3600);
/// The most that is said of the services of one request, in bytes.
const SERVICES_BYTES: usize = 512;
/// What an Agent is told when its work can wait, below the line that
/// names its turn.
const CAN_WAIT: &str = "\nIf you cannot do the task without access that this Agent's owner has to \
give, request it with agent_key_scope_revision. guild_ask is not a way to get access: the ticket \
originator cannot give it. If you also have a question about the task itself, ask it with \
guild_ask first, keep this turn open, and then request the access. Request the access for this \
task even if you requested the same access before, unless a line below says what became of it. \
After a new request in this turn, end the turn. Only if CMA tells you in this same turn that the \
access is ready, and you asked no question, go on with the task instead. Once you ended a turn \
this way, CMA keeps the ticket waiting instead of posting a result, and gives you the task again \
as a new message with the state of the access and any answers. From the end of that turn until \
that message, do not work on the task: a notice that the access is ready does not start it. If a \
turn brings you only such a notice, reply briefly that you wait for the task, and end that turn.";

impl GuildRunner {
    /// The requests of a turn that finished by itself, when the Agent is
    /// still owed an answer to one of them. Empty when it is not, or was
    /// not told that the work can wait.
    pub(super) async fn unanswered(
        &self,
        run: &GuildRun,
        outcome: &GuildLaunchOutcome,
    ) -> Result<Vec<GuildAccessAsked>, GuildShareError> {
        if !run.can_wait
            || outcome.record.state != GuildLaunchUseState::Ended
            || outcome.finish != Some(GuildLaunchFinish::Completed)
        {
            return Ok(Vec::new());
        }
        let asked = self.access.requests.asked(&outcome.record).await?;
        let undecided = asked.iter().any(GuildAccessAsked::open);
        let untold = asked.iter().any(|one| !one.open() && !one.told);
        Ok(match guild_access_step(None, undecided, untold) {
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
        let mut asked = self.unanswered(run, outcome).await?;
        if run.hold.is_none() || asked.is_empty() {
            return Ok(None);
        }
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
        let requests = asked.into_iter().map(|one| one.id).collect();
        count("held", "access");
        Ok(Some(GuildRunEnd::WaitingForAccess { requests }))
    }

    /// Writes down what the work waits for, as it was decided, and until
    /// when. Waiting for the same requests again adds no time. Written
    /// again it changes nothing, and one that was over by then is over
    /// again at the next look.
    pub(super) async fn begins_wait(
        &self,
        run: &GuildRun,
        requests: &[String],
    ) -> Result<(), GuildShareError> {
        let hold = run.hold.as_ref().ok_or(GuildShareError::Unavailable)?;
        let work = GuildWaitOpening {
            share_id: run.share_id.clone(),
            guild_workspace_id: run.guild_workspace_id.clone(),
            agent_ref: run.agent_ref.clone(),
            work_item_id: run.work_item_id.clone(),
            run_id: hold.run_id.clone(),
            requests: requests.to_vec(),
        };
        let until = self.wait_ends(run, requests).await?;
        self.access.waits.open(&work, until).await
    }

    /// When the wait for these requests is over. They were made at the
    /// same times whenever this is asked, so it is the same time too.
    // formal: core — Project the times of the requests on record into the end of their wait. | rules::guild_access_until
    pub(super) async fn wait_ends(
        &self,
        run: &GuildRun,
        requests: &[String],
    ) -> Result<u64, GuildShareError> {
        let asked = self.access.requests.standing(&run.share_id, requests);
        let times: Vec<u64> = asked.await?.iter().map(|one| one.asked_at).collect();
        // No answer can come to requests that are not on record any more.
        Ok(guild_access_until(&times, ACCESS_WAIT_SECONDS).unwrap_or(run.now))
    }

    /// What the Agent is told about access, in this service's own words:
    /// that its work can wait for it, and what became of the access that
    /// the work last waited for.
    pub(super) async fn answered(
        &self,
        run: &GuildRun,
        task: &GuildTask,
    ) -> Result<String, GuildShareError> {
        let mut said = String::new();
        if run.can_wait {
            said.push_str(CAN_WAIT);
        }
        if !task.waited_for.is_empty() {
            let requests = self
                .access
                .requests
                .standing(&run.share_id, &task.waited_for);
            said.push_str(&told(&requests.await?));
        }
        Ok(said)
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
                Ok(Look::TurnedAway(pause)) => self.access.waits.rest(&wait, pause, true).await,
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
            Ok(Some(outcome)) => outcome.grant_ended,
            // The attempt was given back before its Agent had it, so no
            // use names a grant. A refusal here is one for good.
            Ok(None) => {
                let ready = self
                    .launches
                    .ready(&work.share_id, &work.guild_workspace_id);
                match ready.await {
                    Ok(ready) => ready != GuildLaunchReadiness::Ready,
                    Err(GuildLaunchStartError::ShareNotFound) => true,
                    Err(GuildLaunchStartError::Unavailable) => {
                        return Err(GuildShareError::Unavailable)
                    }
                    Err(_) => false,
                }
            }
            Err(GuildLaunchStartError::ShareNotFound) => true,
            Err(_) => return Err(GuildShareError::Unavailable),
        };
        let waited = GuildAccessWait {
            ended,
            now: wait.now,
            until: wait.until,
        };
        match guild_access_step(Some(waited), undecided, false) {
            GuildAccessStep::Wait => return Ok(Look::Again(LOOK_AGAIN)),
            GuildAccessStep::Resume | GuildAccessStep::Finish => {}
        }
        let word = match (ended, undecided || expired) {
            (true, _) => ending::GRANT_ENDED,
            (false, true) => ending::ACCESS_UNANSWERED,
            (false, false) => ending::ACCESS_ANSWERED,
        };
        let answer = self.desk.resume(wait, word, ending::said(word)).await;
        let (said, why) = match &answer {
            GuildResumeAnswer::Resumed => (GuildResumeStanding::Taken, word),
            GuildResumeAnswer::Over => (GuildResumeStanding::Superseded, "over"),
            GuildResumeAnswer::Stopped
            | GuildResumeAnswer::Refused
            | GuildResumeAnswer::Later(_) => (GuildResumeStanding::Unknown, "unknown"),
        };
        if guild_access_settled(said) {
            return Ok(Look::Done(why));
        }
        Ok(match answer {
            GuildResumeAnswer::Stopped => Look::Again(STOPPED),
            GuildResumeAnswer::Refused => Look::TurnedAway(REFUSED),
            GuildResumeAnswer::Later(Some(asked)) => Look::Again(asked),
            _ => Look::Again(LOOK_AGAIN),
        })
    }
}

/// What work that is given again still waits for, or `None` when its
/// Agent can have it. The workspace keeps the requests of a wait it was
/// told of. It gives such work only when that wait has ended there, which
/// a person can do too.
// formal: core — Project the stored wait, its requests and the open question into the exact decision and name what is waited for. | rules::guild_ticket_wait, rules::guild_ticket_need
pub(super) fn still_waits(
    task: &GuildTask,
    wait: Option<&GuildWait>,
    asked: &[GuildAccessAsked],
) -> Option<GuildRunEnd> {
    let requests = wait.map(|wait| wait.work.requests.as_slice());
    let requests = requests.unwrap_or_default();
    let ids: Vec<_> = requests.iter().map(String::as_str).collect();
    let standing: Vec<_> = asked
        .iter()
        .map(|one| (one.id.as_str(), one.open()))
        .collect();
    let kept: Vec<_> = task.waited_for.iter().map(String::as_str).collect();
    let access = wait.map(|wait| guild_ticket_wait(&ids, &standing, &kept, wait.now, wait.until));
    let question = task.open_question.as_ref();
    match (guild_ticket_need(access, question.is_some()), question) {
        (GuildTicketNeed::Access, _) => Some(GuildRunEnd::WaitingForAccess {
            requests: requests.to_vec(),
        }),
        (GuildTicketNeed::Answer, Some(ask_id)) => Some(GuildRunEnd::WaitingForAnswer {
            ask_id: ask_id.clone(),
        }),
        (GuildTicketNeed::Answer | GuildTicketNeed::Nothing, _) => None,
    }
}

/// What a look at work that waits came to.
enum Look {
    Again(Duration),
    TurnedAway(Duration),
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
