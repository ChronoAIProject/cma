use super::*;
use crate::guild_shares::{
    launch::{
        GuildLaunchFinish, GuildLaunchStop, GuildLaunchStopReason, GuildLaunchUse,
        GuildLaunchUseState,
    },
    work::{
        desk::{GuildEndAnswer, GuildEnding, GuildOpenWork, GuildTakeRefusal},
        registration::InMemoryGuildRegistrationStore,
        runs::{GuildTokens, InMemoryGuildRunStore, KEEP_SECONDS},
        turns::{GuildTurnAnswer, GuildTurnLeft},
        waits::{
            GuildAccessAsked, GuildAccessRequests, GuildAccessStanding, GuildResumeAnswer,
            GuildWait, InMemoryGuildWaitStore,
        },
    },
};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId, GuildLaunchGrantId, GuildLaunchUseId},
    sandbox::agent_io::CommandFailureCode,
    AgentId, SubjectId,
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::UNIX_EPOCH,
};

#[path = "runner_intake_tests.rs"]
mod intake;
#[path = "question_access_tests.rs"]
mod question_access_tests;
#[path = "question_tests.rs"]
mod question_tests;
#[path = "waiting_tests.rs"]
mod waiting_tests;
use crate::guild_shares::work::{GuildQuestionCaller, GuildQuestionReply};

const NOW: &str = "2026-12-25T10:00:00Z";
const WORKSPACE: &str = "gws_alpha";
const OWNER: &str = "owner-a";
const AGENT: &str = "agt_a";
const AGENT_REF: &str = "agt_guild_1";
const ITEM: &str = "wi_1";
const RUN: &str = "run_1";
const ANSWER: &str = "All three checks pass.";

fn t0() -> u64 {
    layer2_core::seconds_from_rfc3339(NOW).unwrap()
}

fn stamp(seconds: u64) -> String {
    layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds))
}

fn hold() -> GuildRunHold {
    GuildRunHold {
        run_id: RUN.into(),
        fence: 7,
    }
}

fn task() -> GuildTask {
    GuildTask {
        title: "Check the nightly build".into(),
        goal: "Say whether it passes.".into(),
        acceptance: vec!["All three checks are named.".into()],
        input: None,
        comments: vec!["Please be brief.".into()],
        ..GuildTask::default()
    }
}

fn given(hold: GuildRunHold) -> GuildTakeAnswer {
    GuildTakeAnswer::Taken {
        hold,
        task: Box::new(task()),
    }
}

/// What the workspace is told when work is given back with `word`.
fn given_back(word: &str, counts: bool) -> String {
    format!("end given_back counts={counts} {}", ending::said(word))
}

fn failed(code: &str, again: bool) -> String {
    format!("end failed {code} again={again} {}", ending::said(code))
}

fn done(answer: &str, used: &str) -> String {
    format!("end done {used} {answer}")
}

/// What the workspace is told of finished work that waits for the work
/// that came of it.
const WAITING_FOR_WORK: &str = "end waiting_for_work";

#[derive(Debug, PartialEq, Eq)]
enum QuestionCall {
    Active,
    Outcome,
    Permission,
    Screen,
    Prepare,
    Post,
}

type QuestionCalls = Arc<Mutex<Vec<QuestionCall>>>;

/// A workspace that answers as it is told to and remembers what it was
/// asked. Unless told otherwise it gives the work, counts it as held and
/// takes its ending.
#[derive(Default)]
struct Desk {
    heard: Mutex<Vec<String>>,
    /// The last work it gave, by its hold.
    gave: Mutex<Option<GuildRunHold>>,
    question_calls: QuestionCalls,
    /// The key each asking and each ending came with, in order.
    keys: Mutex<Vec<String>>,
    /// What each ending said the turn used.
    used: Mutex<Vec<Option<GuildTokens>>>,
    takes: Mutex<VecDeque<GuildTakeAnswer>>,
    questions: Mutex<VecDeque<GuildQuestionReply>>,
    keeps: Mutex<VecDeque<GuildKeepAnswer>>,
    ends: Mutex<VecDeque<GuildEndAnswer>>,
    resumes: Mutex<VecDeque<GuildResumeAnswer>>,
    always_keeps: Mutex<Option<GuildKeepAnswer>>,
    always_ends: Mutex<Option<GuildEndAnswer>>,
    stopped: Mutex<Option<bool>>,
    /// A store that goes out of reach the moment the work is given.
    breaks: Mutex<Option<Arc<InMemoryGuildRunStore>>>,
    /// A store that goes out of reach the moment an ending is answered.
    breaks_ending: Mutex<Option<Arc<InMemoryGuildRunStore>>>,
}

impl Desk {
    fn takes(&self, answer: GuildTakeAnswer) {
        self.takes.lock().unwrap().push_back(answer);
    }

    fn keeps(&self, answer: GuildKeepAnswer) {
        self.keeps.lock().unwrap().push_back(answer);
    }

    fn ends(&self, answer: GuildEndAnswer) {
        self.ends.lock().unwrap().push_back(answer);
    }

    fn always_keeps(&self, answer: Option<GuildKeepAnswer>) {
        *self.always_keeps.lock().unwrap() = answer;
    }

    fn always_ends(&self, answer: Option<GuildEndAnswer>) {
        *self.always_ends.lock().unwrap() = answer;
    }

    fn gave(&self) -> Option<GuildRunHold> {
        Some(self.gave.lock().unwrap().clone().unwrap_or_else(hold))
    }

    /// What it was asked since this was last read.
    fn heard(&self) -> Vec<String> {
        std::mem::take(&mut *self.heard.lock().unwrap())
    }

    fn keys(&self) -> Vec<String> {
        std::mem::take(&mut *self.keys.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl GuildWorkDesk for Desk {
    async fn take(&self, run: &GuildRun) -> GuildTakeAnswer {
        tokio::task::yield_now().await;
        assert_eq!(
            (run.work_item_id.as_str(), run.agent_ref.as_str()),
            (ITEM, AGENT_REF)
        );
        self.heard.lock().unwrap().push("take".into());
        self.keys.lock().unwrap().push(run.ask_key.clone());
        let told = self.takes.lock().unwrap().pop_front();
        let answer = told.unwrap_or_else(|| given(hold()));
        if let GuildTakeAnswer::Taken { hold, .. } = &answer {
            *self.gave.lock().unwrap() = Some(hold.clone());
        }
        if let Some(store) = self.breaks.lock().unwrap().take() {
            store.set_down(true);
        }
        answer
    }

    async fn prepare_question(
        &self,
        run: &GuildRun,
        text: &str,
    ) -> Result<String, GuildTakeRefusal> {
        self.question_calls
            .lock()
            .unwrap()
            .push(QuestionCall::Prepare);
        assert_eq!(run.hold, self.gave());
        Ok(text.into())
    }

    async fn post_question(&self, run: &GuildRun, request: &str) -> GuildQuestionReply {
        self.question_calls.lock().unwrap().push(QuestionCall::Post);
        assert_eq!(run.hold, self.gave());
        self.heard.lock().unwrap().push(format!("ask {request}"));
        self.keys
            .lock()
            .unwrap()
            .push(format!("{}-question", run.ask_key));
        self.questions
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(GuildQuestionReply::Posted("ask_one".into()))
    }

    async fn keep(&self, run: &GuildRun, progress: &'static str) -> GuildKeepAnswer {
        tokio::task::yield_now().await;
        assert_eq!(run.hold, self.gave());
        self.heard.lock().unwrap().push(format!("keep {progress}"));
        let told = self.keeps.lock().unwrap().pop_front();
        let always = *self.always_keeps.lock().unwrap();
        told.or(always).unwrap_or(GuildKeepAnswer::Kept)
    }

    async fn end(
        &self,
        run: &GuildRun,
        key: &str,
        ending: &GuildEnding,
        tokens: Option<GuildTokens>,
    ) -> GuildEndAnswer {
        tokio::task::yield_now().await;
        assert_eq!(run.hold, self.gave());
        let used = tokens.map_or("-".to_owned(), |used| {
            format!("{}/{}", used.input, used.output)
        });
        let said = match ending {
            GuildEnding::Done { answer } => format!("end done {used} {answer}"),
            GuildEnding::GivenBack { why, counts } => {
                format!("end given_back counts={counts} {why}")
            }
            GuildEnding::Failed { code, what, again } => {
                format!("end failed {code} again={again} {what}")
            }
            GuildEnding::Waiting { why } => format!("end waiting {why}"),
            GuildEnding::WaitingForWork => WAITING_FOR_WORK.to_owned(),
            GuildEnding::WaitingForAnswer { ask_id } => format!("pause {ask_id} {used}"),
            GuildEnding::WaitingForAccess { why, requests } => {
                format!("pause {} {used} {why}", requests.join("+"))
            }
        };
        self.heard.lock().unwrap().push(said);
        self.keys.lock().unwrap().push(key.to_owned());
        self.used.lock().unwrap().push(tokens);
        let told = self.ends.lock().unwrap().pop_front();
        let always = *self.always_ends.lock().unwrap();
        if let Some(store) = self.breaks_ending.lock().unwrap().take() {
            store.set_down(true);
        }
        told.or(always).unwrap_or(GuildEndAnswer::Accepted)
    }

    async fn resume(&self, wait: &GuildWait, word: &str, note: &'static str) -> GuildResumeAnswer {
        assert_eq!(wait.work.agent_ref, AGENT_REF);
        let (item, run) = (&wait.work.work_item_id, &wait.work.run_id);
        self.heard
            .lock()
            .unwrap()
            .push(format!("resume {item} {run} {note}"));
        self.keys.lock().unwrap().push(wait.key(word));
        let told = self.resumes.lock().unwrap().pop_front();
        told.unwrap_or(GuildResumeAnswer::Resumed)
    }

    async fn stopped(&self, guild_workspace_id: &str) -> Option<bool> {
        assert_eq!(guild_workspace_id, WORKSPACE);
        self.heard.lock().unwrap().push("stopped?".into());
        *self.stopped.lock().unwrap()
    }

    async fn open_work(&self, _: &str, _: Option<&str>) -> Option<GuildOpenWork> {
        None
    }
}

/// The Agent's side: what was put to the Agent and how it came out, set
/// by the test as the Agent's own records would come to say.
struct Launches {
    share: GuildShareId,
    ready: Mutex<Result<GuildLaunchReadiness, GuildLaunchStartError>>,
    /// What the next attempts to put work to the Agent come to instead.
    refusing: Mutex<VecDeque<GuildLaunchStartError>>,
    always_refusing: Mutex<Option<GuildLaunchStartError>>,
    declining: Mutex<Option<GuildLaunchStartError>>,
    records: Mutex<BTreeMap<String, GuildLaunchOutcome>>,
    /// Every command that was created, by its key, with its message.
    commands: Mutex<Vec<(String, String)>>,
    stops: Mutex<Vec<GuildLaunchStopReason>>,
    /// What the workspace had been asked by the time each command was
    /// created.
    heard_before: Mutex<Vec<Vec<String>>>,
    desk: Arc<Desk>,
    down: Mutex<bool>,
    question_answers: Mutex<VecDeque<bool>>,
}

impl Launches {
    fn new(share: &GuildShareId, desk: Arc<Desk>) -> Self {
        Self {
            share: share.clone(),
            ready: Mutex::new(Ok(GuildLaunchReadiness::Ready)),
            refusing: Mutex::default(),
            always_refusing: Mutex::default(),
            declining: Mutex::default(),
            records: Mutex::default(),
            commands: Mutex::default(),
            stops: Mutex::default(),
            heard_before: Mutex::default(),
            desk,
            down: Mutex::default(),
            question_answers: Mutex::default(),
        }
    }

    fn record(&self, key: &str, state: GuildLaunchUseState) -> GuildLaunchUse {
        GuildLaunchUse {
            use_id: GuildLaunchUseId::generate(),
            owner: SubjectId::new(OWNER),
            grant_id: Some(GuildLaunchGrantId::generate()),
            share_id: self.share.clone(),
            agent_id: AgentId(AGENT.into()),
            use_key: key.into(),
            command_id: Some(AgentCommandId::generate()),
            response_id: Some(AgentResponseId::generate()),
            turn_sequence: None,
            state,
            refusal: None,
            admitted_at: NOW.into(),
            started_at: None,
            settled_at: None,
        }
    }

    fn outcome(&self) -> GuildLaunchOutcome {
        self.records.lock().unwrap().get(RUN).cloned().unwrap()
    }

    fn change(&self, change: impl FnOnce(&mut GuildLaunchOutcome)) {
        self.change_run(RUN, change);
    }

    fn change_run(&self, run: &str, change: impl FnOnce(&mut GuildLaunchOutcome)) {
        change(self.records.lock().unwrap().get_mut(run).unwrap());
    }

    /// The share is removed, and the records of its launches with it.
    fn share_goes(&self) {
        self.records.lock().unwrap().clear();
        *self.ready.lock().unwrap() = Err(GuildLaunchStartError::ShareNotFound);
    }

    /// The command took its turn.
    fn begins(&self) {
        self.change(|outcome| {
            outcome.record.state = GuildLaunchUseState::Started;
            outcome.record.turn_sequence = Some(3);
            outcome.record.started_at = Some(NOW.into());
        });
    }

    /// The turn ended by itself at `at`, as `finish` says.
    fn ends(&self, finish: GuildLaunchFinish, at: u64) {
        self.begins();
        self.change(|outcome| {
            outcome.record.state = GuildLaunchUseState::Ended;
            outcome.record.settled_at = Some(stamp(at));
            outcome.finish = Some(finish);
        });
    }

    /// The turn was interrupted at `at`.
    fn interrupted(&self, at: u64) {
        self.begins();
        self.change(|outcome| {
            outcome.record.state = GuildLaunchUseState::Stopped;
            outcome.record.settled_at = Some(stamp(at));
            outcome.finish = Some(GuildLaunchFinish::Cancelled);
        });
    }

    /// The command never took its turn, for `code`.
    fn refused(&self, code: &str, at: u64) {
        self.change(|outcome| {
            outcome.record.state = GuildLaunchUseState::Refused;
            outcome.record.refusal = Some(code.into());
            outcome.record.settled_at = Some(stamp(at));
        });
    }

    fn stopped_for(&self, reason: GuildLaunchStopReason) {
        self.change(|outcome| {
            let at = NOW.into();
            outcome.stop = Some(GuildLaunchStop { reason, at });
        });
    }

    fn reachable(&self) -> Result<(), GuildLaunchStartError> {
        if *self.down.lock().unwrap() {
            Err(GuildLaunchStartError::Unavailable)
        } else {
            Ok(())
        }
    }
}

#[async_trait::async_trait]
impl GuildWorkLaunches for Launches {
    async fn permits_question(&self, _: &GuildLaunchUse, _: &str) -> Result<bool, GuildShareError> {
        self.desk
            .question_calls
            .lock()
            .unwrap()
            .push(QuestionCall::Permission);
        Ok(self
            .question_answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| !self.outcome().grant_ended))
    }
    async fn ready(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
    ) -> Result<GuildLaunchReadiness, GuildLaunchStartError> {
        assert_eq!((share_id, guild_workspace_id), (&self.share, WORKSPACE));
        self.ready.lock().unwrap().clone()
    }

    async fn admit_run(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
        use_key: &str,
        text: &str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        assert_eq!((share_id, guild_workspace_id), (&self.share, WORKSPACE));
        self.reachable()?;
        let mut records = self.records.lock().unwrap();
        if let Some(existing) = records.get(use_key) {
            return Ok(existing.record.clone());
        }
        let refusing = self.refusing.lock().unwrap().pop_front();
        if let Some(error) = refusing.or_else(|| self.always_refusing.lock().unwrap().clone()) {
            return Err(error);
        }
        let record = self.record(use_key, GuildLaunchUseState::Admitted);
        let commands = (use_key.to_owned(), text.to_owned());
        self.commands.lock().unwrap().push(commands);
        let heard = self.desk.heard.lock().unwrap().clone();
        self.heard_before.lock().unwrap().push(heard);
        let outcome = GuildLaunchOutcome {
            record: record.clone(),
            stop: None,
            grant_ended: false,
            finish: None,
            held_up: false,
        };
        records.insert(use_key.to_owned(), outcome);
        Ok(record)
    }

    async fn outcome(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
    ) -> Result<Option<GuildLaunchOutcome>, GuildLaunchStartError> {
        self.desk
            .question_calls
            .lock()
            .unwrap()
            .push(QuestionCall::Outcome);
        assert_eq!(share_id, &self.share);
        self.reachable()?;
        Ok(self.records.lock().unwrap().get(use_key).cloned())
    }

    async fn decline(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
        refusal: &'static str,
    ) -> Result<GuildLaunchUse, GuildLaunchStartError> {
        assert_eq!(share_id, &self.share);
        self.reachable()?;
        if let Some(error) = self.declining.lock().unwrap().clone() {
            return Err(error);
        }
        let mut records = self.records.lock().unwrap();
        if let Some(existing) = records.get(use_key) {
            return Ok(existing.record.clone());
        }
        let mut record = self.record(use_key, GuildLaunchUseState::Refused);
        record.command_id = None;
        record.response_id = None;
        record.refusal = Some(refusal.into());
        record.settled_at = Some(NOW.into());
        let outcome = GuildLaunchOutcome {
            record: record.clone(),
            stop: None,
            grant_ended: false,
            finish: None,
            held_up: false,
        };
        records.insert(use_key.to_owned(), outcome);
        Ok(record)
    }

    async fn request_stop(
        &self,
        share_id: &GuildShareId,
        use_key: &str,
        reason: GuildLaunchStopReason,
    ) -> Result<(), GuildLaunchStartError> {
        assert_eq!((share_id, use_key), (&self.share, RUN));
        self.reachable()?;
        self.stops.lock().unwrap().push(reason);
        let mut records = self.records.lock().unwrap();
        let outcome = records.get_mut(use_key).unwrap();
        if outcome.record.state.open() && outcome.stop.is_none() {
            let at = NOW.into();
            outcome.stop = Some(GuildLaunchStop { reason, at });
        }
        Ok(())
    }
}

/// What the turn left, as the test says the Agent's record reads.
struct Turns(
    Mutex<Result<GuildTurnLeft, GuildShareError>>,
    AgentId,
    QuestionCalls,
);

impl Turns {
    fn leave(&self, answer: GuildTurnAnswer, tokens: Option<(u64, u64)>) {
        let tokens = tokens.map(|(input, output)| GuildTokens { input, output });
        *self.0.lock().unwrap() = Ok(GuildTurnLeft { answer, tokens });
    }

    fn unreadable(&self) {
        *self.0.lock().unwrap() = Err(GuildShareError::Unavailable);
    }
}

#[async_trait::async_trait]
impl GuildTurns for Turns {
    async fn active(&self, _: &GuildQuestionCaller) -> Result<Option<u64>, GuildShareError> {
        self.2.lock().unwrap().push(QuestionCall::Active);
        Ok(Some(3))
    }

    async fn left(&self, agent: &AgentId, turn: u64) -> Result<GuildTurnLeft, GuildShareError> {
        assert_eq!((agent, turn), (&self.1, 3));
        self.0.lock().unwrap().clone()
    }
}

/// What the turn asked its Agent's owner for, and how that stands.
#[derive(Default)]
struct Access {
    asked: Mutex<Vec<GuildAccessAsked>>,
    down: Mutex<bool>,
}

impl Access {
    fn asks(&self, id: &str, standing: GuildAccessStanding, told: bool) {
        let mut asked = self.asked.lock().unwrap();
        asked.retain(|one| one.id != id);
        asked.push(GuildAccessAsked {
            id: id.into(),
            services: vec!["api-github".into()],
            standing,
            told,
            asked_at: t0(),
        });
    }

    fn read(&self) -> Result<Vec<GuildAccessAsked>, GuildShareError> {
        match *self.down.lock().unwrap() {
            true => Err(GuildShareError::Unavailable),
            false => Ok(self.asked.lock().unwrap().clone()),
        }
    }
}

#[async_trait::async_trait]
impl GuildAccessRequests for Access {
    async fn asked(&self, used: &GuildLaunchUse) -> Result<Vec<GuildAccessAsked>, GuildShareError> {
        assert!(used.use_key.starts_with("run_") && used.turn_sequence == Some(3));
        self.read()
    }

    async fn standing(
        &self,
        _: &GuildShareId,
        requests: &[String],
    ) -> Result<Vec<GuildAccessAsked>, GuildShareError> {
        if requests.is_empty() {
            return Ok(Vec::new());
        }
        let mut asked = self.read()?;
        asked.retain(|one| requests.contains(&one.id));
        Ok(asked)
    }
}

/// Takes the word `hidden` out of what it is shown, unless it is down.
#[derive(Default)]
struct Screen {
    down: Mutex<bool>,
    seen: Mutex<usize>,
    question_calls: QuestionCalls,
}

#[async_trait::async_trait]
impl GuildScreen for Screen {
    async fn screened(&self, text: &str) -> Option<String> {
        self.question_calls
            .lock()
            .unwrap()
            .push(QuestionCall::Screen);
        *self.seen.lock().unwrap() += 1;
        if *self.down.lock().unwrap() {
            return None;
        }
        Some(text.replace("hidden", "[REDACTED]"))
    }
}

/// One owner's Agent shared with one workspace, and everything the rounds
/// read and write.
struct World {
    rows: Arc<InMemoryGuildRunStore>,
    /// What the workspace was told of the share. Empty unless a test
    /// lists the share.
    roster: Arc<InMemoryGuildRegistrationStore>,
    desk: Arc<Desk>,
    launches: Arc<Launches>,
    turns: Arc<Turns>,
    screen: Arc<Screen>,
    access: Arc<Access>,
    waits: Arc<InMemoryGuildWaitStore>,
    /// Whether more work may begin to wait for access.
    begin: AtomicBool,
    share: GuildShareId,
}

impl World {
    fn new() -> Self {
        let share = GuildShareId("gsh_0123456789abcdef0123456789abcdef".into());
        let desk = Arc::new(Desk::default());
        let question_calls = desk.question_calls.clone();
        let world = Self {
            rows: Arc::default(),
            roster: Arc::default(),
            launches: Arc::new(Launches::new(&share, desk.clone())),
            desk,
            turns: Arc::new(Turns(
                Mutex::new(Err(GuildShareError::Unavailable)),
                AgentId(AGENT.into()),
                question_calls.clone(),
            )),
            screen: Arc::new(Screen {
                question_calls,
                ..Default::default()
            }),
            access: Arc::default(),
            waits: Arc::default(),
            begin: AtomicBool::new(true),
            share,
        };
        world.waits.set_now(t0());
        world.rows.set_now(t0());
        world
    }

    /// The rounds as one replica runs them.
    fn runner(&self) -> GuildRunner {
        GuildRunner::new(
            self.rows.clone(),
            self.desk.clone(),
            self.launches.clone(),
            self.turns.clone(),
            self.screen.clone(),
            self.roster.clone(),
            GuildAccessWaits {
                begin: self.begin.load(Ordering::Relaxed),
                requests: self.access.clone(),
                waits: self.waits.clone(),
            },
        )
    }

    async fn offer(&self) -> Result<GuildOffered, GuildLaunchStartError> {
        let runner = self.runner();
        runner.offer(&self.share, WORKSPACE, AGENT_REF, ITEM).await
    }

    async fn round(&self) -> GuildRunRound {
        self.runner().round().await
    }

    /// The work was offered, asked for, given, and put to the Agent.
    async fn started() -> Self {
        let world = Self::new();
        assert_eq!(world.offer().await, Ok(GuildOffered::Asking));
        let round = world.round().await;
        assert_eq!((round.taken, round.started, round.deferred), (1, 1, 0));
        assert_eq!(world.desk.heard(), ["take"]);
        world
    }

    /// The same, and the Agent is at work on it.
    async fn working() -> Self {
        let world = Self::started().await;
        world.launches.begins();
        world
    }

    fn now(&self) -> u64 {
        self.rows.now()
    }

    /// Lets `seconds` pass, with a round every five of them.
    async fn pass(&self, seconds: u64) {
        for _ in 0..seconds / 5 {
            self.rows.advance(5);
            self.round().await;
        }
    }

    /// The turn finished by itself just now and left `ANSWER`.
    fn finished(&self) {
        let ended = GuildLaunchFinish::Completed;
        self.launches.ends(ended, self.now());
        let whole = GuildTurnAnswer::Whole(ANSWER.into());
        self.turns.leave(whole, Some((7, 9)));
    }

    async fn phase(&self) -> Option<GuildRunPhase> {
        let run = self.rows.get(&self.share).await.unwrap();
        run.map(|run| run.phase)
    }
}

#[tokio::test]
async fn work_is_asked_for_put_to_the_agent_kept_and_given_up_when_done() {
    let world = World::started().await;
    let commands = world.launches.commands.lock().unwrap().clone();
    assert_eq!(commands.len(), 1);
    let (key, text) = &commands[0];
    assert_eq!(key, RUN);
    // The Agent is told whose words follow before it reads any of them.
    assert!(text.starts_with("This message is a task from a Guild workspace"));
    let told = text.find("Check the nightly build").unwrap();
    assert!(text.find("---").unwrap() < told);
    assert!(text.contains("Say whether it passes.") && text.contains("- Please be brief."));
    assert_eq!(world.phase().await, Some(GuildRunPhase::Held));

    // The workspace hears that the work is held a third of the way
    // through its wait, and says what the Agent is doing with it.
    world.pass(KEEP_SECONDS - 5).await;
    assert_eq!(world.desk.heard(), [""; 0]);
    world.pass(5).await;
    assert_eq!(world.desk.heard(), ["keep queued"]);
    world.launches.begins();
    world.pass(KEEP_SECONDS).await;
    assert_eq!(world.desk.heard(), ["keep working"]);

    world.finished();
    world.rows.advance(5);
    let round = world.round().await;
    assert_eq!((round.closed, round.deferred), (1, 0));
    assert_eq!(world.desk.heard(), [done(ANSWER, "7/9")]);
    assert!(world.rows.is_empty());
    // And the share can take work again.
    assert_eq!(world.offer().await, Ok(GuildOffered::Asking));
}

#[tokio::test]
async fn nothing_is_put_to_the_agent_before_the_workspace_gave_the_work() {
    // Not answered: asked again under the same key, and nothing starts.
    let world = World::new();
    world.offer().await.unwrap();
    for _ in 0..3 {
        world.desk.takes(GuildTakeAnswer::Later(None));
    }
    world
        .desk
        .takes(GuildTakeAnswer::Refused(GuildTakeRefusal::NotOffered));
    world.pass(60).await;
    assert_eq!(world.desk.heard(), ["take"; 4]);
    let keys = world.desk.keys();
    assert!(keys.iter().all(|key| key == &keys[0]));
    assert!(world.launches.commands.lock().unwrap().is_empty());
    assert!(world.rows.is_empty());

    // Never answered: given up when the workspace has stopped waiting.
    let world = World::new();
    world.offer().await.unwrap();
    world
        .desk
        .takes
        .lock()
        .unwrap()
        .extend(vec![GuildTakeAnswer::Later(None); 64]);
    world.pass(HOLD_SECONDS - 5).await;
    assert_eq!(world.phase().await, Some(GuildRunPhase::Claiming));
    world.pass(60).await;
    assert!(world.rows.is_empty());
    assert!(world.launches.commands.lock().unwrap().is_empty());

    // Given: the command is created after the workspace answered.
    let world = World::started().await;
    assert_eq!(*world.launches.heard_before.lock().unwrap(), [vec!["take"]]);
}

#[tokio::test]
async fn work_given_once_starts_one_command_wherever_a_round_stops() {
    // The answer arrives and the store is out of reach before it is
    // written down. The workspace is asked again under the same key.
    let world = World::new();
    world.offer().await.unwrap();
    *world.desk.breaks.lock().unwrap() = Some(world.rows.clone());
    assert_eq!(world.round().await.deferred, 1);
    assert!(world.launches.commands.lock().unwrap().is_empty());
    world.rows.set_down(false);
    world.rows.release_claims();
    assert_eq!(world.phase().await, Some(GuildRunPhase::Claiming));
    assert_eq!(world.round().await.started, 1);
    let keys = world.desk.keys();
    assert_eq!((keys.len(), &keys[0]), (2, &keys[1]));
    assert_eq!(world.launches.commands.lock().unwrap().len(), 1);

    // Written down, and the Agent's side is out of reach. What the work
    // is was not kept, so the workspace says it again.
    let world = World::new();
    world.offer().await.unwrap();
    world
        .launches
        .refusing
        .lock()
        .unwrap()
        .push_back(GuildLaunchStartError::Unavailable);
    let round = world.round().await;
    assert_eq!((round.taken, round.started), (1, 0));
    world.rows.advance(5);
    let round = world.round().await;
    assert_eq!((round.taken, round.started), (0, 1));
    assert_eq!(world.desk.heard(), ["take", "take"]);
    assert_eq!(world.launches.commands.lock().unwrap().len(), 1);

    // A second replica takes the record up while the first still thinks
    // it has it. It reads that the command exists and creates none.
    world.rows.release_claims();
    world.pass(30).await;
    assert_eq!(world.launches.commands.lock().unwrap().len(), 1);
    assert_eq!(world.desk.heard(), [""; 0]);

    // Asked again, the workspace names other work than was written down.
    // Nothing is started for either.
    let world = World::new();
    world.offer().await.unwrap();
    world
        .launches
        .refusing
        .lock()
        .unwrap()
        .push_back(GuildLaunchStartError::Unavailable);
    world.round().await;
    let other = GuildRunHold {
        run_id: "run_2".into(),
        fence: 8,
    };
    world.desk.takes(given(other));
    world.rows.advance(5);
    assert_eq!(world.round().await.closed, 1);
    assert!(world.launches.commands.lock().unwrap().is_empty());
    assert!(world.rows.is_empty());
    // And nothing can be: the id written down has its answer.
    let refused = world.launches.outcome().record;
    assert_eq!(refused.refusal.as_deref(), Some(refusal::NOT_TAKEN));
}

#[tokio::test]
async fn the_workspace_is_told_no_ending_before_the_record_of_the_work_settled() {
    let world = World::working().await;
    world
        .turns
        .leave(GuildTurnAnswer::Whole(ANSWER.into()), Some((7, 9)));
    world.pass(3 * HOLD_SECONDS).await;
    let heard = world.desk.heard();
    assert_eq!(heard.len(), 9);
    assert!(heard.iter().all(|heard| heard == "keep working"));
    assert_eq!(world.phase().await, Some(GuildRunPhase::Held));

    // Nor while a stop was asked for and the turn has not stopped.
    world.desk.keeps(GuildKeepAnswer::Over);
    world.pass(2 * HOLD_SECONDS).await;
    assert_eq!(world.desk.heard(), ["keep working"]);
    assert_eq!(world.phase().await, Some(GuildRunPhase::Lost));
}

#[tokio::test]
async fn work_the_workspace_took_back_is_stopped_and_the_share_takes_no_other_until_it_has() {
    let world = World::working().await;
    world.desk.keeps(GuildKeepAnswer::Over);
    world.pass(KEEP_SECONDS).await;
    assert_eq!(world.desk.heard(), ["keep working"]);
    assert_eq!(
        *world.launches.stops.lock().unwrap(),
        [GuildLaunchStopReason::Withdrawn]
    );
    assert_eq!(world.phase().await, Some(GuildRunPhase::Lost));

    // The turn has not stopped. The share is offered other work and does
    // not ask for it, and the workspace hears nothing of the lost work.
    world.pass(600).await;
    assert_eq!(world.offer().await, Ok(GuildOffered::Occupied));
    assert_eq!(world.desk.heard(), [""; 0]);
    assert_eq!(world.rows.len(), 1);

    world.launches.interrupted(world.now());
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [""; 0]);
    assert!(world.rows.is_empty());
    assert_eq!(world.offer().await, Ok(GuildOffered::Asking));
}

#[tokio::test]
async fn work_is_stopped_ahead_of_when_a_workspace_that_was_not_told_stops_waiting() {
    let world = World::working().await;
    world.desk.always_keeps(Some(GuildKeepAnswer::Later(None)));
    // Told at the start, the workspace waits `HOLD_SECONDS` from then.
    // Until a while before that it is only tried.
    world.pass(HOLD_SECONDS - STOP_AHEAD_SECONDS - 5).await;
    assert!(world.launches.stops.lock().unwrap().is_empty());
    assert!(world.desk.heard().len() > 3);
    // Then the stop is asked for, while the workspace still waits: a
    // stop takes a while to reach a turn. It does not wait for another
    // try, which could take long to fail.
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [""; 0]);
    assert_eq!(
        *world.launches.stops.lock().unwrap(),
        [GuildLaunchStopReason::Unreachable]
    );
    let run = world.rows.get(&world.share).await.unwrap().unwrap();
    assert_eq!(run.phase, GuildRunPhase::Held);
    assert_eq!(world.now() + STOP_AHEAD_SECONDS, run.held_until());
    // It is asked for once, and the workspace is not told again that
    // the work is held.
    world.pass(10).await;
    assert_eq!(world.desk.heard(), [""; 0]);
    assert_eq!(world.launches.stops.lock().unwrap().len(), 1);

    // Once the turn has stopped the workspace is told so, if it can be.
    world.launches.interrupted(world.now());
    world.turns.leave(GuildTurnAnswer::Broken, Some((7, 0)));
    world.desk.ends(GuildEndAnswer::Over);
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [given_back(ending::UNREACHABLE, false)]);
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn work_no_round_looked_at_for_long_is_tried_once_before_it_is_stopped() {
    // No round ran for nearly as long as the workspace waits, and the
    // workspace answers: the work goes on.
    let world = World::working().await;
    world.rows.advance(HOLD_SECONDS - STOP_AHEAD_SECONDS + 5);
    world.round().await;
    assert_eq!(world.desk.heard(), ["keep working"]);
    assert!(world.launches.stops.lock().unwrap().is_empty());
    let run = world.rows.get(&world.share).await.unwrap().unwrap();
    assert_eq!(run.held_until(), world.now() + HOLD_SECONDS);

    // It does not answer: the work is stopped. However long it asked
    // to be left, it is not asked again, and the work is given back as
    // soon as its turn has stopped.
    let world = World::working().await;
    let long = Some(Duration::from_secs(3600));
    world.desk.always_keeps(Some(GuildKeepAnswer::Later(long)));
    world.rows.advance(HOLD_SECONDS - STOP_AHEAD_SECONDS + 5);
    world.round().await;
    assert_eq!(world.desk.heard(), ["keep working"]);
    assert_eq!(
        *world.launches.stops.lock().unwrap(),
        [GuildLaunchStopReason::Unreachable]
    );
    world.pass(10).await;
    assert_eq!(world.desk.heard(), [""; 0]);
    assert_eq!(world.launches.stops.lock().unwrap().len(), 1);
    world.launches.interrupted(world.now());
    world.turns.leave(GuildTurnAnswer::Broken, Some((7, 0)));
    world.desk.ends(GuildEndAnswer::Over);
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [given_back(ending::UNREACHABLE, false)]);
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn a_wait_the_workspace_asked_for_does_not_outlast_its_own() {
    let world = World::working().await;
    let long = Some(Duration::from_secs(3600));
    world.desk.always_keeps(Some(GuildKeepAnswer::Later(long)));
    world.pass(HOLD_SECONDS - STOP_AHEAD_SECONDS).await;
    // Tried when due, and once more shortly before the work has to be
    // stopped. Then it is stopped.
    assert_eq!(world.desk.heard(), ["keep working"; 2]);
    assert_eq!(
        *world.launches.stops.lock().unwrap(),
        [GuildLaunchStopReason::Unreachable]
    );
}

#[tokio::test]
async fn the_workspace_hears_that_work_is_held_until_it_has_the_ending() {
    let world = World::working().await;
    world.pass(KEEP_SECONDS).await;
    assert_eq!(world.desk.heard(), ["keep working"]);
    world.finished();
    world.desk.always_ends(Some(GuildEndAnswer::Later(None)));
    world.pass(2 * HOLD_SECONDS).await;
    let heard = world.desk.heard();
    let kept = heard
        .iter()
        .filter(|heard| *heard == "keep working")
        .count();
    let told = heard
        .iter()
        .filter(|heard| **heard == done(ANSWER, "7/9"))
        .count();
    assert_eq!(kept + told, heard.len());
    // Long past its first wait the workspace still counts the work held.
    assert!(kept >= 3 && told >= 10, "{kept} {told}");
    let run = world.rows.get(&world.share).await.unwrap().unwrap();
    assert_eq!(run.phase, GuildRunPhase::Finishing);
    assert!(run.held_until() > world.now());
    // The ending is told the same way under the same key each time, and
    // not under the one the work was asked for with.
    let keys = world.desk.keys();
    assert!(keys[1..].iter().all(|key| key == &keys[1]));
    assert_ne!(keys[0], keys[1]);

    world.desk.always_ends(None);
    world.pass(60).await;
    assert_eq!(world.desk.heard().last(), Some(&done(ANSWER, "7/9")));
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn an_ending_is_still_told_when_the_workspace_stopped_counting_the_work_held() {
    let world = World::working().await;
    world.finished();
    world.desk.always_ends(Some(GuildEndAnswer::Later(None)));
    world.desk.always_keeps(Some(GuildKeepAnswer::Over));
    world.pass(2 * HOLD_SECONDS).await;
    let heard = world.desk.heard();
    // It is told once that the work is held, hears that it is not, and
    // is not told again. The ending goes on being told.
    assert_eq!(
        heard
            .iter()
            .filter(|heard| *heard == "keep working")
            .count(),
        1
    );
    assert!(heard.len() > 10);
    assert!(world.launches.stops.lock().unwrap().is_empty());
    world.desk.always_ends(Some(GuildEndAnswer::Over));
    world.pass(60).await;
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn work_stays_held_while_its_ending_cannot_be_read() {
    let world = World::working().await;
    world.finished();
    world.turns.unreadable();
    world.pass(2 * HOLD_SECONDS).await;
    assert_eq!(world.desk.heard(), ["keep working"; 6]);
    assert_eq!(world.phase().await, Some(GuildRunPhase::Held));
    world
        .turns
        .leave(GuildTurnAnswer::Whole(ANSWER.into()), Some((7, 9)));
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [done(ANSWER, "7/9")]);
}

#[tokio::test]
async fn a_finished_answer_still_goes_to_a_stopped_workspace() {
    // The workspace took the work back, and the turn finished by itself
    // before it could be stopped.
    async fn lost() -> World {
        let world = World::working().await;
        world.desk.keeps(GuildKeepAnswer::Over);
        world.pass(KEEP_SECONDS).await;
        assert_eq!(world.phase().await, Some(GuildRunPhase::Lost));
        world.desk.heard();
        world
    }

    let world = lost().await;
    world.finished();
    // Whether the workspace is stopped is not known yet.
    world.pass(30).await;
    assert_eq!(world.phase().await, Some(GuildRunPhase::Lost));
    assert!(world.desk.heard().iter().all(|heard| heard == "stopped?"));
    *world.desk.stopped.lock().unwrap() = Some(true);
    world.pass(60).await;
    assert_eq!(
        world.desk.heard(),
        ["stopped?".to_owned(), done(ANSWER, "7/9")]
    );
    assert!(world.rows.is_empty());

    // So does a failure that trying again would not mend.
    let world = lost().await;
    let budget = Some(CommandFailureCode::OwnerBudgetExhausted);
    world
        .launches
        .ends(GuildLaunchFinish::Failed(budget), world.now());
    world.turns.leave(GuildTurnAnswer::Broken, Some((7, 0)));
    *world.desk.stopped.lock().unwrap() = Some(true);
    world.pass(5).await;
    let told = failed(ending::NEEDS_PERSON, false);
    assert_eq!(world.desk.heard(), ["stopped?".to_owned(), told]);

    // A workspace that is not stopped took the work back for another
    // reason, and hears nothing.
    let world = lost().await;
    world.finished();
    *world.desk.stopped.lock().unwrap() = Some(false);
    world.pass(5).await;
    assert_eq!(world.desk.heard(), ["stopped?"]);
    assert!(world.rows.is_empty());

    // Nor is anything told of a turn that did not finish by itself, or
    // of a failure another attempt may mend. The workspace is not asked.
    let world = lost().await;
    world.launches.interrupted(world.now());
    *world.desk.stopped.lock().unwrap() = Some(true);
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [""; 0]);
    assert!(world.rows.is_empty());

    let world = lost().await;
    let lost_runtime = Some(CommandFailureCode::RuntimeLost);
    world
        .launches
        .ends(GuildLaunchFinish::Failed(lost_runtime), world.now());
    world.turns.leave(GuildTurnAnswer::Broken, None);
    *world.desk.stopped.lock().unwrap() = Some(true);
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [""; 0]);
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn work_that_never_took_its_turn_is_given_back() {
    // (the reason recorded, the stop recorded, what the workspace hears)
    let unstarted = Some(GuildLaunchStopReason::Unstarted);
    let cases = [
        (
            "queue_timeout",
            None,
            given_back(ending::NOT_STARTED, false),
        ),
        (
            "sandbox_revive_timeout",
            None,
            given_back(ending::NOT_STARTED, false),
        ),
        (
            "session_capacity_unavailable",
            None,
            given_back(ending::NOT_STARTED, false),
        ),
        ("runtime_lost", None, given_back(ending::NOT_STARTED, false)),
        (
            "authority_revoked",
            None,
            given_back(ending::NOT_STARTED, false),
        ),
        (
            refusal::NOT_GRANTED,
            None,
            given_back(ending::NOT_STARTED, false),
        ),
        (
            refusal::NOT_TAKEN,
            None,
            given_back(ending::NOT_STARTED, false),
        ),
        // Only a person can mend these, and the attempt is held against
        // the work so that the workspace gives it to one in the end.
        (
            "owner_budget_exhausted",
            None,
            given_back(ending::NEEDS_PERSON, true),
        ),
        (
            "platform_budget_exhausted",
            None,
            given_back(ending::NEEDS_PERSON, true),
        ),
        (
            "credential_setup_required",
            None,
            given_back(ending::NEEDS_PERSON, true),
        ),
        (
            "connections_required",
            None,
            given_back(ending::NEEDS_PERSON, true),
        ),
        // Not known to pass by itself.
        (
            "execution_failed",
            None,
            given_back(ending::NOT_STARTED, true),
        ),
        (
            "a_reason_of_a_later_version",
            None,
            given_back(ending::NOT_STARTED, true),
        ),
        // It waited too long for its turn, whatever was recorded then.
        (
            "owner_budget_exhausted",
            unstarted,
            given_back(ending::NOT_STARTED, false),
        ),
        (
            refusal::TASK_REJECTED,
            None,
            failed(ending::TASK_REJECTED, false),
        ),
    ];
    for (code, stop, told) in cases {
        let world = World::started().await;
        if let Some(reason) = stop {
            world.launches.stopped_for(reason);
        }
        world.launches.refused(code, world.now());
        world.pass(5).await;
        assert_eq!(world.desk.heard(), [told], "{code}");
        assert!(world.rows.is_empty(), "{code}");
    }
}

#[tokio::test]
async fn a_turn_that_ended_is_told_as_it_ended() {
    let ended = |finish| move |world: &World| world.launches.ends(finish, world.now());
    let failed_for = |code| ended(GuildLaunchFinish::Failed(code));
    type Left = (GuildTurnAnswer, Option<(u64, u64)>);
    type Case = (Box<dyn Fn(&World)>, Left, String);
    let whole = || GuildTurnAnswer::Whole(ANSWER.into());
    let cases: Vec<Case> = vec![
        (
            Box::new(ended(GuildLaunchFinish::Completed)),
            (whole(), Some((7, 9))),
            done(ANSWER, "7/9"),
        ),
        // The Agent did the work, and doing it again would repeat it.
        (
            Box::new(ended(GuildLaunchFinish::Completed)),
            (GuildTurnAnswer::Broken, Some((7, 9))),
            failed(ending::OUTPUT_INCOMPLETE, false),
        ),
        (
            Box::new(ended(GuildLaunchFinish::Completed)),
            (GuildTurnAnswer::Unread, Some((7, 9))),
            done(ending::WITHHELD, "7/9"),
        ),
        (
            Box::new(failed_for(Some(CommandFailureCode::RuntimeLost))),
            (GuildTurnAnswer::Broken, Some((7, 9))),
            failed("runtime_lost", true),
        ),
        (
            Box::new(failed_for(Some(CommandFailureCode::TurnBudgetExhausted))),
            (GuildTurnAnswer::Broken, Some((7, 9))),
            failed(ending::NEEDS_PERSON, false),
        ),
        (
            Box::new(failed_for(Some(CommandFailureCode::AuthorityRevoked))),
            (GuildTurnAnswer::Broken, Some((7, 9))),
            failed("authority_revoked", false),
        ),
        (
            Box::new(failed_for(None)),
            (GuildTurnAnswer::Broken, Some((7, 9))),
            failed(ending::TURN_FAILED, true),
        ),
        // An allowance that could not be asked about for a moment is not
        // told by its name: it would read as the owner's being used up.
        (
            Box::new(failed_for(Some(CommandFailureCode::BudgetUnavailable))),
            (GuildTurnAnswer::Broken, Some((7, 9))),
            failed(ending::TURN_FAILED, true),
        ),
        (
            Box::new(ended(GuildLaunchFinish::Cancelled)),
            (GuildTurnAnswer::Broken, Some((7, 9))),
            failed(ending::INTERRUPTED, false),
        ),
    ];
    for (settle, (answer, tokens), told) in cases {
        let world = World::working().await;
        settle(&world);
        world.turns.leave(answer, tokens);
        world.pass(5).await;
        assert_eq!(world.desk.heard(), std::slice::from_ref(&told), "{told}");
        // Whatever the ending, the workspace hears what the turn used.
        let used = Some(GuildTokens {
            input: 7,
            output: 9,
        });
        assert_eq!(*world.desk.used.lock().unwrap(), [used], "{told}");
        assert!(world.rows.is_empty(), "{told}");
    }
}

#[tokio::test]
async fn a_workspace_is_not_told_what_stands_in_the_way_on_the_owners_side() {
    // Everyone in the workspace reads what work failed for. What only the
    // Agent's owner can mend says something of the owner's account, so
    // each such reason leaves as the same word. The owner reads which it
    // was in this service.
    for code in [
        CommandFailureCode::OwnerBudgetExhausted,
        CommandFailureCode::TurnBudgetExhausted,
        CommandFailureCode::PlatformBudgetExhausted,
        CommandFailureCode::CredentialSetupRequired,
        CommandFailureCode::ConnectionsRequired,
    ] {
        let world = World::working().await;
        let finish = GuildLaunchFinish::Failed(Some(code));
        world.launches.ends(finish, world.now());
        world.turns.leave(GuildTurnAnswer::Broken, Some((7, 9)));
        world.pass(5).await;
        let heard = world.desk.heard();
        assert_eq!(heard, [failed(ending::NEEDS_PERSON, false)], "{code:?}");
        let told = heard[0].to_lowercase();
        for word in ["budget", "credential", "connection", "exhausted"] {
            assert!(!told.contains(word), "{code:?}");
        }
    }
}

#[tokio::test]
async fn a_turn_that_was_stopped_is_told_by_why_it_was() {
    type Arrange = fn(&World);
    let overdue = format!("end waiting {}", ending::said(ending::APPROVAL_OVERDUE));
    let cases: [(Arrange, Option<String>); 4] = [
        // It waited for its owner's approval longer than work may. The
        // workspace keeps the work for when a person acts.
        (
            |world| {
                world
                    .launches
                    .stopped_for(GuildLaunchStopReason::ApprovalOverdue)
            },
            Some(overdue),
        ),
        // The owner's permission ended while the Agent was at work.
        (
            |world| world.launches.change(|outcome| outcome.grant_ended = true),
            Some(given_back(ending::GRANT_ENDED, false)),
        ),
        // Someone stopped the turn, the owner among them.
        (|_| {}, Some(failed(ending::INTERRUPTED, false))),
        // The workspace took the work back and is told nothing.
        (
            |world| world.launches.stopped_for(GuildLaunchStopReason::Withdrawn),
            None,
        ),
    ];
    for (arrange, told) in cases {
        let world = World::working().await;
        arrange(&world);
        world.launches.interrupted(world.now());
        world.turns.leave(GuildTurnAnswer::Broken, Some((7, 9)));
        world.pass(5).await;
        let heard = world.desk.heard();
        match told {
            Some(told) => assert_eq!(heard, [told]),
            None => assert_eq!(heard, [""; 0]),
        }
        assert!(world.rows.is_empty());
    }
}

#[tokio::test]
async fn an_answer_leaves_only_looked_through_and_no_longer_than_the_workspace_takes() {
    // What looks like a credential is taken out.
    let world = World::working().await;
    world
        .launches
        .ends(GuildLaunchFinish::Completed, world.now());
    let answer = GuildTurnAnswer::Whole("The key is hidden, as asked.".into());
    world.turns.leave(answer, Some((7, 9)));
    world.pass(5).await;
    assert_eq!(
        world.desk.heard(),
        [done("The key is [REDACTED], as asked.", "7/9")]
    );

    // Cut to what the workspace takes, after it was looked through.
    let world = World::working().await;
    world
        .launches
        .ends(GuildLaunchFinish::Completed, world.now());
    let long = "é".repeat(30_000);
    world
        .turns
        .leave(GuildTurnAnswer::Whole(long), Some((7, 9)));
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [done(&"é".repeat(20_000), "7/9")]);

    // It could not be looked through: the workspace is told where the
    // answer is, and none of what it says.
    let world = World::working().await;
    world.finished();
    *world.screen.down.lock().unwrap() = true;
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [done(ending::WITHHELD, "7/9")]);
}

#[tokio::test]
async fn an_ending_told_again_reads_the_answer_again_and_looks_through_it_again() {
    let world = World::working().await;
    world.finished();
    world.desk.ends(GuildEndAnswer::Later(None));
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [done(ANSWER, "7/9")]);
    assert_eq!(*world.screen.seen.lock().unwrap(), 1);
    // The answer is not kept with the record, so it is read again.
    world.desk.ends(GuildEndAnswer::Later(None));
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [done(ANSWER, "7/9")]);
    assert_eq!(*world.screen.seen.lock().unwrap(), 2);
    let keys = world.desk.keys();
    assert_eq!(keys[1], keys[2]);

    // It can no longer be looked through. What was decided cannot be
    // told, so under a new key the workspace is told where the answer is.
    *world.screen.down.lock().unwrap() = true;
    world.pass(10).await;
    assert_eq!(world.desk.heard(), [done(ending::WITHHELD, "7/9")]);
    assert_ne!(world.desk.keys()[0], keys[1]);
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn an_ending_whose_key_was_used_for_another_is_told_under_a_new_one() {
    let world = World::working().await;
    world.finished();
    world.desk.ends(GuildEndAnswer::KeyUsed);
    world.pass(10).await;
    assert_eq!(
        world.desk.heard(),
        [done(ANSWER, "7/9"), done(ANSWER, "7/9")]
    );
    let keys = world.desk.keys();
    assert_ne!(keys[1], keys[2]);
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn finished_work_the_workspace_will_not_take_is_told_another_way_before_it_is_let_go() {
    use GuildEndAnswer::{Refused, Unfinished};
    let incomplete = failed(ending::OUTPUT_INCOMPLETE, false);
    let waiting = WAITING_FOR_WORK.to_owned();
    // (what the workspace answers in turn, what it is told after the
    // answer it refused)
    let cases = [
        // Work that came of this work is still open: the workspace keeps
        // the work until that has closed.
        (vec![Unfinished], vec![waiting.clone()]),
        // Refused however often it is said: the work failed, and is not
        // to be done again.
        (vec![Refused], vec![incomplete.clone()]),
        // Each in turn.
        (
            vec![Unfinished, Refused],
            vec![waiting.clone(), incomplete.clone()],
        ),
        // That refused as well, nothing is left to say.
        (vec![Refused, Refused], vec![incomplete.clone()]),
        (
            vec![Unfinished, Refused, Refused],
            vec![waiting, incomplete],
        ),
    ];
    for (answers, then) in cases {
        let world = World::working().await;
        world.finished();
        for answer in &answers {
            world.desk.ends(*answer);
        }
        world.pass(30).await;
        let mut heard = vec![done(ANSWER, "7/9")];
        heard.extend(then);
        assert_eq!(world.desk.heard(), heard, "{answers:?}");
        // Each way of saying it is a telling of its own, and what the
        // turn used goes with every one of them.
        let under = world.desk.keys();
        let distinct: std::collections::BTreeSet<_> = under.iter().collect();
        assert_eq!(distinct.len(), 1 + heard.len(), "{answers:?}");
        let used = Some(GuildTokens {
            input: 7,
            output: 9,
        });
        assert_eq!(
            *world.desk.used.lock().unwrap(),
            vec![used; heard.len()],
            "{answers:?}"
        );
        assert!(world.rows.is_empty(), "{answers:?}");
    }

    // Work that did not finish has nothing else to be said of it. The
    // record goes, and nothing is told again.
    let world = World::working().await;
    world.launches.interrupted(world.now());
    world.turns.leave(GuildTurnAnswer::Broken, Some((7, 9)));
    world.desk.ends(Refused);
    world.pass(30).await;
    assert_eq!(world.desk.heard(), [failed(ending::INTERRUPTED, false)]);
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn an_ending_said_another_way_is_written_down_before_the_workspace_hears_it() {
    let world = World::working().await;
    world.finished();
    world.desk.ends(GuildEndAnswer::Unfinished);
    // The workspace's answer arrives, and the store is out of reach
    // before the other way of saying it is written down.
    *world.desk.breaks_ending.lock().unwrap() = Some(world.rows.clone());
    world.rows.advance(5);
    assert_eq!(world.round().await.deferred, 1);
    assert_eq!(world.desk.heard(), [done(ANSWER, "7/9")]);
    world.rows.set_down(false);
    world.rows.release_claims();

    // What is told next is what the record holds: the same ending under
    // the same key. The other is told once it is written down.
    world.desk.ends(GuildEndAnswer::Unfinished);
    world.pass(5).await;
    assert_eq!(
        world.desk.heard(),
        [done(ANSWER, "7/9"), WAITING_FOR_WORK.to_owned()]
    );
    let under = world.desk.keys();
    assert!(under[1] == under[2] && under[2] != under[3]);
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn what_a_turn_used_is_waited_for_a_little_and_then_left_out() {
    let world = World::working().await;
    world
        .launches
        .ends(GuildLaunchFinish::Completed, world.now());
    world
        .turns
        .leave(GuildTurnAnswer::Whole(ANSWER.into()), None);
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [""; 0]);
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [done(ANSWER, "-")]);

    // Written meanwhile, it is told.
    let world = World::working().await;
    world
        .launches
        .ends(GuildLaunchFinish::Completed, world.now());
    world
        .turns
        .leave(GuildTurnAnswer::Whole(ANSWER.into()), None);
    world.pass(5).await;
    world
        .turns
        .leave(GuildTurnAnswer::Whole(ANSWER.into()), Some((7, 9)));
    world.pass(5).await;
    assert_eq!(world.desk.heard(), [done(ANSWER, "7/9")]);
}

#[tokio::test]
async fn work_that_cannot_be_put_to_the_agent_is_recorded_so_and_then_given_back() {
    // Refused for now: the record says the work will not start, and only
    // then is the workspace told.
    let limit = GuildLaunchStartError::DailyLimitReached {
        retry_at: "2026-12-26T00:00:00Z".into(),
    };
    for error in [limit, GuildLaunchStartError::Disabled] {
        let world = World::new();
        world.offer().await.unwrap();
        *world.launches.always_refusing.lock().unwrap() = Some(error);
        let round = world.round().await;
        assert_eq!((round.taken, round.started, round.closed), (1, 0, 1));
        let outcome = world.launches.outcome();
        assert_eq!(outcome.record.refusal.as_deref(), Some(refusal::NOT_TAKEN));
        assert_eq!(
            world.desk.heard(),
            ["take".to_owned(), given_back(ending::NOT_STARTED, false)]
        );
        assert!(world.launches.commands.lock().unwrap().is_empty());
    }

    // The Agent would not be given the task as it is written.
    let world = World::new();
    world.offer().await.unwrap();
    let invalid = GuildLaunchStartError::Invalid("invalid message");
    *world.launches.always_refusing.lock().unwrap() = Some(invalid);
    world.round().await;
    assert_eq!(
        world.desk.heard(),
        ["take".to_owned(), failed(ending::TASK_REJECTED, false)]
    );

    // Not known yet: the work stays held, and is given back when it has
    // waited as long as work may wait to be started.
    let world = World::new();
    world.offer().await.unwrap();
    *world.launches.always_refusing.lock().unwrap() = Some(GuildLaunchStartError::Busy);
    world.pass(ADMIT_SECONDS).await;
    assert_eq!(world.phase().await, Some(GuildRunPhase::Held));
    // What the work is was not kept, so the workspace says it again each
    // time, and is asked less often each time.
    let heard = world.desk.heard();
    assert!((3..8).contains(&heard.len()) && heard.iter().all(|heard| heard == "take"));
    world.pass(60).await;
    assert_eq!(world.desk.heard(), [given_back(ending::NOT_STARTED, false)]);
    assert!(world.rows.is_empty());
    assert!(world.launches.commands.lock().unwrap().is_empty());
}

#[tokio::test]
async fn work_of_a_share_that_is_gone_is_given_back_with_no_record_to_stand_for_it() {
    let world = World::new();
    world.offer().await.unwrap();
    *world.launches.always_refusing.lock().unwrap() = Some(GuildLaunchStartError::ShareNotFound);
    *world.launches.declining.lock().unwrap() = Some(GuildLaunchStartError::ShareNotFound);
    assert_eq!(world.round().await.closed, 1);
    assert_eq!(
        world.desk.heard(),
        ["take".to_owned(), given_back(ending::NOT_STARTED, false)]
    );
    assert!(world.launches.records.lock().unwrap().is_empty());
}

#[tokio::test]
async fn work_nearly_waited_out_is_kept_before_the_agent_is_started_on_it() {
    let world = World::new();
    world.offer().await.unwrap();
    world
        .desk
        .takes
        .lock()
        .unwrap()
        .extend(vec![GuildTakeAnswer::Later(None); 7]);
    world.pass(HOLD_SECONDS - 45).await;
    assert_eq!(world.phase().await, Some(GuildRunPhase::Claiming));
    assert_eq!(world.desk.heard(), ["take"; 7]);
    world.pass(5).await;
    assert_eq!(world.desk.heard(), ["take", "keep queued"]);
    assert_eq!(world.launches.commands.lock().unwrap().len(), 1);

    // The workspace no longer counts it as held: nothing is started.
    let world = World::new();
    world.offer().await.unwrap();
    world
        .desk
        .takes
        .lock()
        .unwrap()
        .extend(vec![GuildTakeAnswer::Later(None); 7]);
    world.pass(HOLD_SECONDS - 45).await;
    world.desk.keeps(GuildKeepAnswer::Over);
    world.pass(5).await;
    assert!(world.launches.commands.lock().unwrap().is_empty());
    assert!(world.rows.is_empty());
}

#[tokio::test]
async fn an_offer_is_taken_up_only_for_a_share_that_would_start_the_work() {
    let world = World::new();
    let refused = GuildLaunchReadiness::Refused(refusal::NOT_GRANTED);
    *world.launches.ready.lock().unwrap() = Ok(refused);
    assert_eq!(
        world.offer().await,
        Ok(GuildOffered::Refused(refusal::NOT_GRANTED))
    );
    *world.launches.ready.lock().unwrap() = Err(GuildLaunchStartError::AgentBusy);
    assert_eq!(world.offer().await, Err(GuildLaunchStartError::AgentBusy));
    assert!(world.rows.is_empty());
    assert_eq!(world.round().await, GuildRunRound::default());
    assert_eq!(world.desk.heard(), [""; 0]);

    *world.launches.ready.lock().unwrap() = Ok(GuildLaunchReadiness::Ready);
    let runner = world.runner();
    let share = &world.share;
    for (agent, item) in [("", ITEM), (AGENT_REF, "a b"), (AGENT_REF, "")] {
        let offered = runner.offer(share, WORKSPACE, agent, item).await;
        assert!(matches!(offered, Err(GuildLaunchStartError::Invalid(_))));
    }
    assert_eq!(world.offer().await, Ok(GuildOffered::Asking));
    assert_eq!(world.offer().await, Ok(GuildOffered::Occupied));
    assert_eq!(world.rows.len(), 1);
}

#[tokio::test]
async fn a_record_that_cannot_be_gone_on_with_does_not_hold_up_the_others() {
    let world = World::working().await;
    world.rows.advance(5);
    // Two more shares ask for work. One is found before the share at
    // work, and one after it.
    for share in [
        "gsh_00000000000000000000000000000000",
        "gsh_ffffffffffffffffffffffffffffffff",
    ] {
        let opening = GuildRunOpening {
            share_id: GuildShareId(share.into()),
            guild_workspace_id: WORKSPACE.into(),
            agent_ref: AGENT_REF.into(),
            work_item_id: ITEM.into(),
            ask_key: format!("cma-{share}"),
        };
        assert_eq!(world.rows.open(&opening).await, Ok(true));
        world
            .desk
            .takes(GuildTakeAnswer::Refused(GuildTakeRefusal::NotOffered));
    }
    // What is recorded of the Agent's work cannot be read.
    *world.launches.down.lock().unwrap() = true;
    let round = world.round().await;
    assert_eq!((round.attended, round.deferred, round.closed), (3, 1, 2));
    assert_eq!(world.desk.heard(), ["take", "take"]);
    assert_eq!(world.rows.len(), 1);
    assert_eq!(world.phase().await, Some(GuildRunPhase::Held));
}

#[tokio::test]
async fn a_round_that_cannot_read_leaves_the_record_for_the_next() {
    let world = World::working().await;
    *world.launches.down.lock().unwrap() = true;
    world.rows.advance(5);
    let round = world.round().await;
    assert_eq!((round.attended, round.deferred), (1, 1));
    // The claim was given up, so the next round need not wait it out.
    *world.launches.down.lock().unwrap() = false;
    world.rows.advance(5);
    assert_eq!(world.round().await.attended, 1);

    world.rows.set_down(true);
    assert_eq!(world.round().await.deferred, 1);
}
