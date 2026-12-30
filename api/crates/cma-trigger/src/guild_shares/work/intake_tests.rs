use super::*;
use crate::guild_shares::work::{
    desk::{GuildEndAnswer, GuildEnding, GuildKeepAnswer, GuildOpenWork, GuildTakeAnswer},
    events::{GuildWorkEvent, GuildWorkEventStore, InMemoryGuildWorkEventStore},
    registration::{
        GuildRegistrationStep, GuildRegistrationStore, GuildTold, InMemoryGuildRegistrationStore,
    },
    runs::{
        GuildRun, GuildRunChange, GuildRunHold, GuildRunOpening, GuildTokens, InMemoryGuildRunStore,
    },
    GuildAvailability, GuildResumeAnswer, GuildWait, SWEEP_CLAIM_SECONDS, SWEEP_SECONDS,
};
use std::collections::{BTreeMap, VecDeque};

const WORKSPACE: &str = "gws_alpha";
const ELSEWHERE: &str = "gws_beta";

fn share(name: &str) -> GuildShareId {
    GuildShareId(format!("gsh_{name}"))
}

/// A workspace that is only ever asked whether it is stopped and what
/// work it has open, and answers as it is told to.
#[derive(Default)]
struct Desk {
    stopped: Mutex<Option<bool>>,
    /// What it answers each time it is asked for open work. With none
    /// left it has no open work.
    pages: Mutex<VecDeque<Option<GuildOpenWork>>>,
    asked: Mutex<Vec<String>>,
}

impl Desk {
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }

    /// What it answers the next time it is asked for open work: each
    /// piece with the Agents it is for.
    fn has(&self, items: Vec<(&str, Vec<&str>)>, next: Option<&str>) {
        let items = items.into_iter().map(|(item, candidates)| {
            let candidates = candidates.into_iter().map(str::to_owned);
            (item.to_owned(), candidates.collect())
        });
        let page = GuildOpenWork {
            items: items.collect(),
            next: next.map(str::to_owned),
        };
        self.pages.lock().unwrap().push_back(Some(page));
    }
}

#[async_trait]
impl GuildWorkDesk for Desk {
    async fn take(&self, _: &GuildRun) -> GuildTakeAnswer {
        unreachable!("finding work asks for none")
    }

    async fn keep(&self, _: &GuildRun, _: &'static str) -> GuildKeepAnswer {
        unreachable!("finding work keeps none")
    }

    async fn end(
        &self,
        _: &GuildRun,
        _: &str,
        _: &GuildEnding,
        _: Option<GuildTokens>,
    ) -> GuildEndAnswer {
        unreachable!("finding work ends none")
    }

    async fn resume(&self, _: &GuildWait, _: &str, _: &'static str) -> GuildResumeAnswer {
        unreachable!("finding work resumes none")
    }

    async fn stopped(&self, guild_workspace_id: &str) -> Option<bool> {
        let asked = format!("stopped {guild_workspace_id}");
        self.asked.lock().unwrap().push(asked);
        *self.stopped.lock().unwrap()
    }

    async fn open_work(
        &self,
        guild_workspace_id: &str,
        after: Option<&str>,
    ) -> Option<GuildOpenWork> {
        let asked = format!("open {guild_workspace_id} {}", after.unwrap_or("-"));
        self.asked.lock().unwrap().push(asked);
        let page = self.pages.lock().unwrap().pop_front();
        page.unwrap_or_else(|| Some(GuildOpenWork::default()))
    }
}

/// Shares that take every offer unless told what to say instead.
#[derive(Default)]
struct Taker {
    offers: Mutex<Vec<String>>,
    says: Mutex<BTreeMap<String, Result<GuildOffered, GuildLaunchStartError>>>,
}

impl Taker {
    fn says(&self, share: &GuildShareId, answer: Result<GuildOffered, GuildLaunchStartError>) {
        self.says.lock().unwrap().insert(share.to_string(), answer);
    }

    fn offers(&self) -> Vec<String> {
        std::mem::take(&mut *self.offers.lock().unwrap())
    }
}

#[async_trait]
impl GuildWorkTaker for Taker {
    async fn offer(
        &self,
        share_id: &GuildShareId,
        guild_workspace_id: &str,
        agent_ref: &str,
        work_item_id: &str,
    ) -> Result<GuildOffered, GuildLaunchStartError> {
        let offer = format!("{share_id} {guild_workspace_id} {agent_ref} {work_item_id}");
        self.offers.lock().unwrap().push(offer);
        let says = self.says.lock().unwrap().get(share_id.as_str()).cloned();
        says.unwrap_or(Ok(GuildOffered::Asking))
    }
}

struct World {
    events: Arc<InMemoryGuildWorkEventStore>,
    roster: Arc<InMemoryGuildRegistrationStore>,
    runs: Arc<InMemoryGuildRunStore>,
    desk: Arc<Desk>,
    taker: Arc<Taker>,
    intake: GuildWorkIntake,
}

impl World {
    fn new() -> Self {
        let events = Arc::new(InMemoryGuildWorkEventStore::default());
        let roster = Arc::new(InMemoryGuildRegistrationStore::default());
        let runs = Arc::new(InMemoryGuildRunStore::default());
        let (desk, taker) = (Arc::new(Desk::default()), Arc::new(Taker::default()));
        let intake = GuildWorkIntake::new(
            events.clone(),
            roster.clone(),
            runs.clone(),
            desk.clone(),
            taker.clone(),
        );
        Self {
            events,
            roster,
            runs,
            desk,
            taker,
            intake,
        }
    }

    /// The workspace was told that `share` takes work, under `agent_ref`,
    /// and its open work was looked for since.
    async fn listed(&self, share: &GuildShareId, workspace: &str, agent_ref: &str) {
        let rows = &self.roster;
        rows.enroll(share, workspace).await.unwrap();
        let claimed = rows.claim().await.unwrap().unwrap();
        let told = GuildTold::Listed {
            availability: GuildAvailability::Active,
        };
        assert!(rows.intend(&claimed, &told).await.unwrap());
        let confirmed = GuildRegistrationStep::Confirmed {
            agent_ref: agent_ref.into(),
            look_again: None,
        };
        assert!(rows.settle(&claimed, &confirmed).await.unwrap());
        assert_eq!(rows.sweep().await.unwrap().as_deref(), Some(workspace));
        rows.swept(workspace).await.unwrap();
    }

    /// The workspace says that something changed.
    async fn hears(&self, id: &str, workspace: &str, change: GuildWorkChange) {
        let event = GuildWorkEvent {
            event_id: id.into(),
            guild_workspace_id: workspace.into(),
            sequence: None,
            change,
        };
        assert_eq!(self.events.record(&[event]).await, Ok(1));
    }

    async fn offered(&self, id: &str, item: &str, candidates: &[&str]) {
        let change = GuildWorkChange::WorkOffered {
            work_item_id: item.into(),
            candidates: candidates.iter().map(|id| (*id).to_owned()).collect(),
        };
        self.hears(id, WORKSPACE, change).await;
    }

    /// Time passes on every clock.
    async fn pass(&self, seconds: u64) {
        self.events.advance(seconds);
        self.roster.advance(seconds);
        self.runs.advance(seconds);
        tokio::time::advance(Duration::from_secs(seconds)).await;
    }

    /// `share` holds work the workspace gave it as `run_id`.
    async fn holding(&self, share: &GuildShareId, workspace: &str, run_id: &str) {
        let opening = GuildRunOpening {
            share_id: share.clone(),
            guild_workspace_id: workspace.into(),
            agent_ref: "agt_1".into(),
            work_item_id: "wi_held".into(),
            ask_key: format!("ask-{run_id}"),
        };
        assert!(self.runs.open(&opening).await.unwrap());
        let claimed = self.runs.claim().await.unwrap().unwrap();
        let hold = GuildRunHold {
            run_id: run_id.into(),
            fence: 1,
        };
        let taken = GuildRunChange::Taken(hold);
        assert!(self.runs.change(&claimed, &taken).await.unwrap());
        let later = Duration::from_secs(600);
        assert!(self.runs.rest(&claimed, later, false).await.unwrap());
    }

    async fn run(&self, share: &GuildShareId) -> GuildRun {
        self.runs.get(share).await.unwrap().unwrap()
    }
}

fn offer(share: &GuildShareId, agent_ref: &str, item: &str) -> String {
    format!("{share} {WORKSPACE} {agent_ref} {item}")
}

#[tokio::test(start_paused = true)]
async fn offered_work_goes_to_the_first_listed_share_that_takes_it() {
    let world = World::new();
    let (one, two, other) = (share("one"), share("two"), share("other"));
    world.listed(&one, WORKSPACE, "agt_1").await;
    world.listed(&two, WORKSPACE, "agt_2").await;
    world.listed(&other, ELSEWHERE, "agt_3").await;

    // The first share it is for holds other work. An Agent this service
    // does not have listed there, and a share of another workspace that
    // happens to go by the same id, are not offered it.
    world.taker.says(&one, Ok(GuildOffered::Occupied));
    world
        .offered("evt_1", "wi_1", &["agt_9", "agt_2", "agt_1", "agt_3"])
        .await;
    let round = world.intake.round().await;
    assert_eq!((round.attended, round.offered, round.deferred), (1, 1, 0));
    let offers = [offer(&one, "agt_1", "wi_1"), offer(&two, "agt_2", "wi_1")];
    assert_eq!(world.taker.offers(), offers);
    assert_eq!(world.events.waiting(), 0);
    // Nothing was asked of the workspace for it.
    assert!(world.desk.asked().is_empty());

    // The same word arriving again is not acted on again.
    let change = GuildWorkChange::WorkOffered {
        work_item_id: "wi_1".into(),
        candidates: vec!["agt_2".into()],
    };
    let again = GuildWorkEvent {
        event_id: "evt_1".into(),
        guild_workspace_id: WORKSPACE.into(),
        sequence: None,
        change,
    };
    assert_eq!(world.events.record(&[again]).await, Ok(0));
    assert_eq!(world.intake.round().await.attended, 0);
    assert!(world.taker.offers().is_empty());
}

#[tokio::test(start_paused = true)]
async fn work_no_share_can_take_yet_is_offered_again_and_other_work_is_let_go() {
    let world = World::new();
    let one = share("one");
    world.listed(&one, WORKSPACE, "agt_1").await;

    // Its Agent is at other work. The offer is put off, longer each time.
    world
        .taker
        .says(&one, Err(GuildLaunchStartError::AgentBusy));
    world.offered("evt_1", "wi_1", &["agt_1"]).await;
    for wait in [30, 60, 120] {
        assert_eq!(world.intake.round().await.attended, 1);
        assert_eq!(world.events.waiting(), 1);
        world.pass(wait - 1).await;
        assert_eq!(world.intake.round().await.attended, 0);
        world.pass(1).await;
    }
    world.taker.says(&one, Ok(GuildOffered::Asking));
    let round = world.intake.round().await;
    assert_eq!((round.attended, round.offered), (1, 1));
    assert_eq!(world.events.waiting(), 0);
    assert_eq!(world.taker.offers().len(), 4);

    // A share that takes no work as things stand lets the offer go, and
    // what its workspace is told of it is worked out anew.
    let refusals = [
        Ok(GuildOffered::Refused("not_granted")),
        Err(GuildLaunchStartError::DailyLimitReached {
            retry_at: "2026-12-26T00:00:00Z".into(),
        }),
        Err(GuildLaunchStartError::Disabled),
    ];
    for (nth, refusal) in refusals.into_iter().enumerate() {
        assert!(world.roster.due_in(&one).unwrap() > 0);
        world.taker.says(&one, refusal);
        let id = format!("evt_r{nth}");
        world.offered(&id, "wi_2", &["agt_1"]).await;
        let round = world.intake.round().await;
        assert_eq!((round.attended, round.offered), (1, 0));
        assert_eq!(world.events.waiting(), 0);
        assert_eq!(world.roster.due_in(&one), Some(0));
        // The rounds that tell the workspace find nothing new to say.
        let claimed = world.roster.claim().await.unwrap().unwrap();
        let unchanged = GuildRegistrationStep::Unchanged { look_again: None };
        assert!(world.roster.settle(&claimed, &unchanged).await.unwrap());
    }

    // A share that waits after work it could not start is not asked.
    world.taker.offers();
    world.roster.cool(&one, "run_1").await.unwrap();
    world.offered("evt_2", "wi_3", &["agt_1"]).await;
    let round = world.intake.round().await;
    assert_eq!((round.attended, round.offered), (1, 0));
    assert!(world.taker.offers().is_empty());
    assert_eq!(world.events.waiting(), 0);
}

#[tokio::test(start_paused = true)]
async fn word_that_work_moved_has_the_workspace_asked_about_that_work() {
    let world = World::new();
    let (one, two) = (share("one"), share("two"));
    world.holding(&one, WORKSPACE, "run_1").await;
    world.holding(&two, WORKSPACE, "run_2").await;
    let moved = GuildWorkChange::RunEnded {
        work_item_id: "wi_held".into(),
        run_id: "run_2".into(),
        state: "released".into(),
    };
    world.hears("evt_1", WORKSPACE, moved).await;
    assert_eq!(world.intake.round().await.attended, 1);
    assert_eq!(world.events.waiting(), 0);

    // The work it names is due, to be asked about. Nothing is decided
    // from the word itself, and no other work is touched.
    let due = world.runs.claim().await.unwrap().unwrap();
    assert_eq!(due.share_id, two);
    assert!(due.keep_due.is_some_and(|at| at <= due.now) && !due.halted);
    assert!(world.runs.claim().await.unwrap().is_none());
    assert!(world.run(&one).await.keep_due > Some(due.now));
}

#[tokio::test(start_paused = true)]
async fn a_workspace_is_asked_whether_it_is_stopped_before_its_work_is() {
    let world = World::new();
    let (one, other) = (share("one"), share("other"));
    world.listed(&one, WORKSPACE, "agt_1").await;
    world.holding(&one, WORKSPACE, "run_1").await;
    world.holding(&other, ELSEWHERE, "run_2").await;
    let stopped = |stopped| GuildWorkChange::WorkspaceStopChanged { stopped };

    // It does not say: the word is kept, and acted on later.
    world.hears("evt_1", WORKSPACE, stopped(true)).await;
    let round = world.intake.round().await;
    assert_eq!((round.attended, round.deferred), (1, 0));
    assert_eq!(world.events.waiting(), 1);
    assert!(!world.run(&one).await.halted);
    let asked = format!("stopped {WORKSPACE}");
    assert_eq!(world.desk.asked(), [asked.as_str()]);

    // It says that it is not stopped, whatever the word said: a stop
    // may have been lifted since. Its work goes on, and what it was
    // told of its shares is told again where it had refused.
    *world.desk.stopped.lock().unwrap() = Some(false);
    world.pass(30).await;
    assert_eq!(world.intake.round().await.attended, 1);
    assert_eq!(world.events.waiting(), 0);
    assert!(!world.run(&one).await.halted);
    assert_eq!(world.roster.due_in(&one), Some(0));
    assert!(world.desk.asked().contains(&asked));

    // It says that it is stopped. The work held for it is stopped, and
    // work held for another workspace is not.
    *world.desk.stopped.lock().unwrap() = Some(true);
    world.hears("evt_2", WORKSPACE, stopped(false)).await;
    assert_eq!(world.intake.round().await.attended, 1);
    assert!(world.run(&one).await.halted);
    assert!(!world.run(&other).await.halted);
    assert_eq!(world.desk.asked(), [asked]);
}

#[tokio::test(start_paused = true)]
async fn word_of_an_agent_or_a_connection_has_the_listing_looked_at() {
    let world = World::new();
    let (one, two, other) = (share("one"), share("two"), share("other"));
    world.listed(&one, WORKSPACE, "agt_1").await;
    world.listed(&two, WORKSPACE, "agt_2").await;
    world.listed(&other, ELSEWHERE, "agt_3").await;
    let row = |share: &GuildShareId| {
        let rows = world.roster.rows();
        rows.into_iter().find(|row| &row.share_id == share).unwrap()
    };

    let changed = GuildWorkChange::AgentChanged {
        agent_id: "agt_2".into(),
    };
    world.hears("evt_1", WORKSPACE, changed).await;
    assert_eq!(world.intake.round().await.attended, 1);
    assert!(row(&two).questioned() && !row(&one).questioned());
    assert_eq!(world.roster.due_in(&two), Some(0));
    assert!(world.roster.due_in(&one).unwrap() > 0);

    world
        .hears("evt_2", WORKSPACE, GuildWorkChange::ConnectionChanged)
        .await;
    assert_eq!(world.intake.round().await.attended, 1);
    assert!(row(&one).reconnected && row(&two).reconnected && !row(&other).reconnected);
    assert_eq!(world.roster.due_in(&one), Some(0));
    assert_eq!(world.events.waiting(), 0);
    assert!(world.desk.asked().is_empty() && world.taker.offers().is_empty());
}

#[tokio::test(start_paused = true)]
async fn each_workspace_is_asked_for_its_open_work_every_half_hour() {
    let world = World::new();
    let (one, two) = (share("one"), share("two"));
    world.listed(&one, WORKSPACE, "agt_1").await;
    world.listed(&two, WORKSPACE, "agt_2").await;
    assert_eq!(world.intake.round().await, GuildIntakeRound::default());

    // An offer never arrived. Each share is offered one piece of work,
    // and no more is read once every share has been.
    world.pass(SWEEP_SECONDS).await;
    let work = vec![
        ("wi_1", vec!["agt_1", "agt_2"]),
        ("wi_2", vec!["agt_1"]),
        ("wi_3", vec!["agt_2"]),
    ];
    world.desk.has(work, Some("page-2"));
    let round = world.intake.round().await;
    assert_eq!((round.swept, round.offered, round.deferred), (1, 2, 0));
    let offers = [offer(&one, "agt_1", "wi_1"), offer(&two, "agt_2", "wi_3")];
    assert_eq!(world.taker.offers(), offers);
    assert_eq!(world.desk.asked(), [format!("open {WORKSPACE} -")]);

    // Not again until half an hour has passed, however many rounds.
    world.pass(SWEEP_SECONDS - 30).await;
    assert_eq!(world.intake.round().await.swept, 0);
    world.pass(30).await;
    assert_eq!(world.intake.round().await.swept, 1);
    world.desk.asked();
    world.taker.offers();

    // Work for nobody listed here is read past, page after page.
    world.pass(SWEEP_SECONDS).await;
    world
        .desk
        .has(vec![("wi_4", vec!["agt_9"])], Some("page-2"));
    world.desk.has(vec![("wi_5", vec!["agt_2"])], None);
    let round = world.intake.round().await;
    assert_eq!((round.swept, round.offered), (1, 1));
    assert_eq!(world.taker.offers(), [offer(&two, "agt_2", "wi_5")]);
    let asked = ["-", "page-2"].map(|after| format!("open {WORKSPACE} {after}"));
    assert_eq!(world.desk.asked(), asked);
}

#[tokio::test(start_paused = true)]
async fn a_workspace_that_does_not_say_what_it_has_open_is_asked_again_sooner() {
    let world = World::new();
    let one = share("one");
    world.listed(&one, WORKSPACE, "agt_1").await;
    world.pass(SWEEP_SECONDS).await;
    world.desk.pages.lock().unwrap().push_back(None);
    let round = world.intake.round().await;
    assert_eq!((round.swept, round.offered, round.deferred), (0, 0, 1));

    world.pass(SWEEP_CLAIM_SECONDS - 30).await;
    assert_eq!(world.intake.round().await, GuildIntakeRound::default());
    world.pass(30).await;
    world.desk.has(vec![("wi_1", vec!["agt_1"])], None);
    let round = world.intake.round().await;
    assert_eq!((round.swept, round.offered), (1, 1));

    // A share that could take work again has it looked for at once.
    world.pass(30).await;
    world.roster.look(WORKSPACE).await.unwrap();
    assert_eq!(world.intake.round().await.swept, 1);
    // Where every share waits after work it could not start, the
    // workspace is not asked at all.
    world.pass(30).await;
    world.desk.asked();
    world.roster.cool(&one, "run_1").await.unwrap();
    world.roster.look(WORKSPACE).await.unwrap();
    assert_eq!(world.intake.round().await.swept, 1);
    assert!(world.desk.asked().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_round_that_cannot_reach_its_records_leaves_everything_as_it_is() {
    let world = World::new();
    let one = share("one");
    world.listed(&one, WORKSPACE, "agt_1").await;
    world.offered("evt_1", "wi_1", &["agt_1"]).await;

    // The events cannot be read.
    world.events.fail(true);
    assert_eq!(world.intake.round().await.deferred, 1);
    world.events.fail(false);
    // The shares cannot be read: the offer is kept and tried again.
    world.roster.fail(true);
    let round = world.intake.round().await;
    assert_eq!((round.attended, round.offered, round.deferred), (1, 0, 1));
    assert_eq!(world.events.waiting(), 1);
    world.roster.fail(false);
    world.pass(30).await;
    let round = world.intake.round().await;
    assert_eq!((round.attended, round.offered), (1, 1));
    assert_eq!(world.events.waiting(), 0);
}
