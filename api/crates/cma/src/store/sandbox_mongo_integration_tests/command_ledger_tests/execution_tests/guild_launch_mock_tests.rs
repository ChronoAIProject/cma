//! The whole way with the Guild program itself in Guild's place: the
//! rounds as a deployment puts them together, the clients as they are
//! deployed, the route Guild's events come in by, and a real replica
//! set. What came of each step is read back from Guild, as the people of
//! a workspace would read it, and not only from this service's records.
//!
//! The Agent's turn is not run. What its runtime would report is written
//! to the Agent's record, as in the tests beside these. So these say what
//! this service and Guild do with a turn, and nothing of a runtime.
//!
//! The Guild program is the one Guild publishes for each version. These
//! tests run where `CMA_TEST_GUILD_MOCK` names it, and nowhere else.
use super::*;
use crate::guild::{local_guild, GuildAgentDirectory};
use cma_trigger::guild_shares::work::{GuildRegistrar, GuildWorkIntake};
use reqwest::Method;
use serde_json::Value;
use std::process::{Child, Command, Stdio};
use std::time::Instant;

/// Names the Guild program to run against. Only these tests read it.
const PROGRAM: &str = "CMA_TEST_GUILD_MOCK";
/// What this service is called at Guild. No person here goes by it.
const SERVICE: &str = "cma-runtime";
/// Who keeps the workspace. The owner of the Agent is a member of it.
const KEEPER: &str = "keeper";
/// How long a step may take. Guild waits ten seconds by itself before it
/// gives out work that came back.
const PATIENCE: Duration = Duration::from_secs(90);
const STEP: Duration = Duration::from_millis(250);

/// The Guild program, started for one test and stopped with it.
struct Guild {
    program: Child,
    origin: String,
    http: reqwest::Client,
    calls: AtomicUsize,
}

impl Drop for Guild {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

impl Guild {
    async fn start() -> Self {
        let Ok(program) = std::env::var(PROGRAM) else {
            panic!("{PROGRAM} names no Guild program");
        };
        // A port nobody listens on. It is free again once this is dropped.
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let listen = format!("127.0.0.1:{port}");
        let started = Command::new(program)
            .args(["mock", "--listen", &listen])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let guild = Self {
            program: started.expect("the Guild program starts"),
            origin: format!("http://{listen}"),
            http: reqwest::Client::new(),
            calls: AtomicUsize::new(0),
        };
        let ready = format!("{}/readyz", guild.origin);
        for _ in 0..100 {
            let answer = guild.http.get(&ready).send().await;
            if answer.is_ok_and(|answer| answer.status().is_success()) {
                return guild;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the Guild program did not get ready");
    }

    /// One call as the person `who`: the status, and what was answered.
    async fn asks(&self, who: &str, method: Method, path: &str, body: Value) -> (u16, Value) {
        let count = self.calls.fetch_add(1, Ordering::SeqCst);
        let address = format!("{}{path}", self.origin);
        let mut request = self
            .http
            .request(method.clone(), address)
            .bearer_auth(format!("dev-person-{who}"));
        if method == Method::POST {
            request = request.header("Idempotency-Key", format!("mock-test-{count}"));
        }
        if !body.is_null() {
            request = request.json(&body);
        }
        let answer = request.send().await.expect("Guild answers");
        let status = answer.status().as_u16();
        let said = answer.text().await.unwrap();
        (status, serde_json::from_str(&said).unwrap_or(Value::Null))
    }

    /// A call that has to succeed.
    async fn does(&self, who: &str, method: Method, path: &str, body: Value) -> Value {
        let (status, said) = self.asks(who, method, path, body).await;
        assert!((200..300).contains(&status), "{path}: {status} {said}");
        said
    }

    async fn reads(&self, who: &str, path: &str) -> Value {
        self.does(who, Method::GET, path, Value::Null).await
    }

    fn signalled(&self, signal: &str) {
        let id = self.program.id().to_string();
        let sent = Command::new("kill").args([signal, &id]).status();
        assert!(sent.is_ok_and(|sent| sent.success()));
    }

    /// Holds the program still, or lets it go on. Held still it keeps
    /// what it knows and answers nobody.
    fn held_still(&self, still: bool) {
        self.signalled(if still { "-STOP" } else { "-CONT" });
    }

    /// Ends the program. What it knew is gone with it, and nobody
    /// listens where it did.
    fn ended(&self) {
        self.signalled("-KILL");
    }
}

fn word(said: &Value, at: &str) -> String {
    let found = said.pointer(at).and_then(Value::as_str);
    found
        .unwrap_or_else(|| panic!("nothing at {at}"))
        .to_owned()
}

/// A workspace at Guild that works with this service, the owner's Agent
/// shared with it under a grant, and everything a deployment runs for it.
struct Stage {
    world: World,
    sent: Sent,
    guild: Guild,
    workspace: String,
    runtime: String,
    /// The Agent's owner, as Guild knows them.
    owner: String,
    client: Arc<GuildAgentDirectory>,
    /// What looks through all that leaves for Guild. It finds nothing.
    scanner: TestScanner,
    listing: GuildRegistrar,
    runner: Arc<GuildRunner>,
    intake: GuildWorkIntake,
    ending: GuildLaunchEnding,
    /// Where Guild's events come in.
    serving: tokio::task::JoinHandle<()>,
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

impl Stage {
    async fn open(prefix: &str) -> Self {
        Self::open_within(prefix, None).await
    }

    /// `approval_wait` is how long a turn begun for Guild may wait for
    /// one approval here.
    async fn open_within(prefix: &str, approval_wait: Option<Duration>) -> Self {
        let guild = Guild::start().await;
        let space = json!({"owner": {"type": "person", "id": KEEPER},
            "name": "Mock test", "key_prefix": "MCK"});
        let space = guild
            .does(KEEPER, Method::POST, "/v1/workspaces", space)
            .await;
        let workspace = word(&space, "/id");

        // Guild sends its events to this service's own route, signed
        // with what it gave when the runtime was made.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let push = format!("http://{address}/api/v1/guild/events");
        let runtime = json!({"name": "CMA", "principal": SERVICE, "visibility": "public",
            "delivery": {"type": "push", "url": push}});
        let made = guild
            .does(KEEPER, Method::POST, "/v1/runtimes", runtime)
            .await;
        let runtime = word(&made, "/runtime/id");
        let signing = word(&made, "/signing_secret/secret");

        let sent = Sent::default();
        let controls = [RuntimeCapability::Interrupt];
        let input = Some(sent.sender());
        let world = World::heard_in(prefix, limits(5, 20), &controls, input, &workspace).await;
        crate::store::prepare_guild_registrations_for_test(&world.database).await;
        crate::store::prepare_guild_runs_for_test(&world.database).await;
        crate::store::prepare_guild_events_for_test(&world.database).await;
        crate::store::prepare_account_notices_for_test(&world.database).await;
        let store = &world.process.store;

        let events = Arc::new(store.guild_work_events());
        let taking =
            GuildEventIntake::new(move || signing_keys_in(&signing), runtime.clone(), events);
        let route = layer1_public::rest::signed_deliveries::guild_events_router(Arc::new(taking));
        let serving = tokio::spawn(async move {
            let _ = axum::serve(listener, route).await;
        });

        let owner = world.agent.owner.as_str().to_owned();
        let member = format!("/v1/workspaces/{workspace}/members/{owner}");
        let joins = json!({"display_name": "Owner", "role": "member"});
        guild.does(KEEPER, Method::PUT, &member, joins).await;
        let connection = format!("/v1/workspaces/{workspace}/runtimes/{runtime}");
        let scopes = json!({"scopes": ["agents_manage", "work_perform"]});
        guild.does(KEEPER, Method::PUT, &connection, scopes).await;

        let client = local_guild(&guild.origin, &runtime, &format!("dev-service-{SERVICE}"));
        let scanner = TestScanner::new("printf '[]'");
        let screen = Arc::new(scanner.screen());
        let listing = crate::composition::guild_registration_rounds(
            store,
            client.clone(),
            screen.clone(),
            world.policy,
        );
        let launches = world.process.launches.clone();
        let (runner, intake) =
            crate::composition::guild_run_rounds(store, client.clone(), screen, launches);
        let ending = world.process.ending_within(approval_wait);
        Self {
            world,
            sent,
            guild,
            workspace,
            runtime,
            owner,
            client,
            scanner,
            listing,
            runner,
            intake,
            ending,
            serving,
        }
    }

    fn place(&self, rest: &str) -> String {
        format!("/v1/workspaces/{}{rest}", self.workspace)
    }

    /// Sets `field` of the share's record in `collection` to long ago,
    /// as time alone would make it. A share with no record there has
    /// nothing that could be due.
    async fn overdue(&self, collection: &str, field: &str) {
        let long_ago = mongodb::bson::DateTime::from_millis(0);
        let id = self.world.share.share_id.as_str();
        let rows = self.world.database.collection::<Document>(collection);
        let due = doc! {"$set": {field: long_ago}};
        rows.update_one(doc! {"_id": id}, due).await.unwrap();
    }

    /// What a deployment does about what Guild said and about the list
    /// of Agents, once.
    async fn lists(&self) {
        self.overdue(REGISTRATIONS, "due_at").await;
        self.intake.round().await;
        self.listing.round().await;
    }

    /// What a deployment does about work that is held and about turns
    /// begun under a grant, once. Guild is told that work is held only
    /// when that is due, or when it said something of the work.
    async fn carries(&self) {
        self.overdue(RUNS, "due_at").await;
        self.runner.round().await;
        self.ending.round().await;
    }

    /// Everything a deployment does by the clock, once.
    async fn pass(&self) {
        self.lists().await;
        self.carries().await;
    }

    /// What the turn under way has used so far is counted.
    async fn spends(&self) {
        let agent = self.world.agent_now().await;
        let used = ConversationUsage {
            turn_id: "guild-turn".into(),
            input_tokens: USED.0,
            output_tokens: USED.1,
            last_input_tokens: USED.0,
            last_output_tokens: USED.1,
            context_used: 4_000,
            context_window: Some(8_000),
            counters_reset: false,
        };
        DurableAgentUpdateRecorder::new(self.world.process.store.clone())
            .record_update(
                &self.world.agent.id,
                agent.conversation.runtime_generation.unwrap(),
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::Usage(used),
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
    }

    fn patient(since: Instant, what: &str) {
        assert!(since.elapsed() < PATIENCE, "{what}");
    }

    /// Rounds until Guild lists the Agent in `state`. Gives Guild's id
    /// for it.
    async fn agent_is(&self, state: &str) -> String {
        let since = Instant::now();
        loop {
            self.pass().await;
            let listed = self.guild.reads(KEEPER, &self.place("/agents")).await;
            let agents = listed["items"].as_array().cloned().unwrap_or_default();
            let ours = |agent: &&Value| agent["runtime_id"] == self.runtime.as_str();
            if let Some(agent) = agents.iter().find(ours) {
                if agent["state"] == state {
                    return word(agent, "/id");
                }
            }
            Self::patient(since, "Guild does not list the Agent so");
            tokio::time::sleep(STEP).await;
        }
    }

    /// The owner gives the Agent work at Guild. Gives Guild's id for it.
    async fn gives(&self, title: &str, more: Value) -> String {
        let agent = self.agent_is("active").await;
        let mut work = json!({"title": title, "goal": "Say whether the build passes.",
            "assignee": {"type": "agent", "id": agent}});
        if let (Some(work), Some(more)) = (work.as_object_mut(), more.as_object()) {
            work.extend(more.clone());
        }
        let path = self.place("/work-items");
        word(
            &self
                .guild
                .does(&self.owner, Method::POST, &path, work)
                .await,
            "/id",
        )
    }

    /// What Guild says of a piece of work.
    async fn item(&self, item: &str) -> Value {
        let path = self.place(&format!("/work-items/{item}"));
        self.guild.reads(&self.owner, &path).await
    }

    /// Every time Guild gave the work out, oldest first.
    async fn runs(&self, item: &str) -> Vec<Value> {
        let path = self.place(&format!("/work-items/{item}/runs"));
        let said = self.guild.reads(&self.owner, &path).await;
        let mut runs = said["items"].as_array().cloned().unwrap_or_default();
        runs.sort_by_key(|run| run["fence"].as_u64());
        runs
    }

    /// The states of the times Guild gave the work out, oldest first.
    async fn run_states(&self, item: &str) -> Vec<String> {
        let runs = self.runs(item).await;
        runs.iter().map(|run| word(run, "/state")).collect()
    }

    /// How often Guild counts the work as tried, and as come back.
    async fn counts(&self, item: &str) -> (u64, u64) {
        let said = self.item(item).await;
        let count = |name: &str| said[name].as_u64().unwrap();
        (count("attempts"), count("returns"))
    }

    /// Waits until Guild says that what it sends to this service is in
    /// `state`: `healthy` once all of it was taken, and `retrying` while
    /// the last of it was not.
    async fn sending_is(&self, state: &str) {
        let since = Instant::now();
        loop {
            let listed = self.guild.reads(KEEPER, &self.place("/runtimes")).await;
            if listed["items"][0]["delivery_state"] == state {
                return;
            }
            Self::patient(since, "Guild does not say so of what it sends");
            tokio::time::sleep(STEP).await;
        }
    }

    /// Rounds until Guild says the work is in `status`.
    async fn item_is(&self, item: &str, status: &str) -> Value {
        let since = Instant::now();
        loop {
            self.pass().await;
            let said = self.item(item).await;
            if said["status"] == status {
                return said;
            }
            Self::patient(since, "Guild does not say so of the work");
            tokio::time::sleep(STEP).await;
        }
    }

    /// Rounds until work was put to the Agent, and a worker begins the
    /// turn. Gives the run as the owner reads it, and the command.
    async fn begins(&self) -> (GuildLaunchUse, AdmittedAgentCommand) {
        let since = Instant::now();
        loop {
            self.pass().await;
            let uses = self.world.uses().await;
            let waits = |run: &&GuildLaunchUse| run.state == GuildLaunchUseState::Admitted;
            if let Some(record) = uses.iter().find(waits) {
                let waiting = self.world.command(record).await;
                self.world.process.work("replica-one", &waiting).await;
                let command = self.world.command(record).await;
                assert_eq!(command.status, AgentResponseStatus::InProgress);
                return (record.clone(), command);
            }
            Self::patient(since, "no work was put to the Agent");
            tokio::time::sleep(STEP).await;
        }
    }

    /// Rounds until the turn was asked to stop for the `nth` time under
    /// the grant. No worker has delivered that yet.
    async fn stop_is_asked(&self, nth: usize) {
        let since = Instant::now();
        while self.world.stops().await.len() < nth {
            Self::patient(since, "the turn was not asked to stop");
            tokio::time::sleep(STEP).await;
            self.pass().await;
        }
    }

    /// Rounds until the turn is asked to stop for the `nth` time under
    /// the grant, and then lets it stop.
    async fn stops(&self, command: &AdmittedAgentCommand, nth: usize) {
        let since = Instant::now();
        while !self.stopped(command, nth).await {
            Self::patient(since, "the turn was not asked to stop");
            tokio::time::sleep(STEP).await;
            self.pass().await;
        }
    }

    /// Whether the turn was asked to stop for the `nth` time under the
    /// grant. If it was, a worker delivers that, and the runtime reports
    /// what the turn used and that it was cancelled.
    async fn stopped(&self, command: &AdmittedAgentCommand, nth: usize) -> bool {
        let stops = self.world.stops().await;
        let Some(stop) = stops.get(nth - 1) else {
            return false;
        };
        self.world.process.work("replica-one", stop).await;
        self.spends().await;
        let ended = self.world.turn_ends(command, TurnStopReason::Cancelled);
        assert_eq!(ended.await, AgentResponseStatus::Cancelled);
        true
    }

    /// Rounds until this service keeps no record of work for the share.
    async fn lets_go(&self) {
        let since = Instant::now();
        while self.world.held().await.is_some() {
            Self::patient(since, "the work is still on record here");
            tokio::time::sleep(STEP).await;
            self.pass().await;
        }
    }

    /// A few rounds with nothing waited for, as time passing.
    async fn idles(&self) {
        for _ in 0..4 {
            self.pass().await;
            tokio::time::sleep(STEP).await;
        }
    }

    async fn close(self) {
        self.serving.abort();
        self.world.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn work_guild_gives_is_done_and_handed_in_with_its_answer_and_what_it_used() {
    let stage = Stage::open("guild_mock_main").await;
    // The workspace is told of the Agent as one that takes work.
    let agent = stage.agent_is("active").await;
    let listed = stage.place(&format!("/agents/{agent}"));
    let listed = stage.guild.reads(KEEPER, &listed).await;
    assert_eq!(listed["external_id"], stage.world.share.share_id.as_str());
    assert_eq!(listed["access"], "owner");

    // Its owner gives it work there. Guild says so to this service, the
    // work is asked for, given, and put to the Agent.
    let item = stage.gives(TITLE, json!({})).await;
    let (_, command) = stage.begins().await;
    assert!(stage.sent.all().contains(TITLE));
    let working = stage.item(&item).await;
    assert_eq!(working["status"], "working");
    assert_eq!(working["attempts"], 0);
    let events = stage.world.database.collection::<Document>(EVENTS);
    let offered = events.count_documents(doc! {"kind": "work_offered"});
    assert_eq!(offered.await.unwrap(), 1);

    // The time to tell Guild that the work is held comes. Guild is told
    // that the Agent works on it, and shows that.
    assert!(stage.runs(&item).await[0]["progress"].is_null());
    stage.overdue(RUNS, "keep_due").await;
    stage.carries().await;
    let told = stage.runs(&item).await.remove(0);
    assert_eq!(told["state"], "active");
    assert_eq!(told["progress"]["message"], "working");
    let held = stage.world.held().await.unwrap();
    assert_eq!(held.get_i64("attempts").ok(), Some(0));
    let next = held.get_datetime("keep_due").unwrap();
    assert!(*next > mongodb::bson::DateTime::now());

    // The Agent answers and its turn ends. Guild has the work as done,
    // with the answer and with what the turn used.
    let ended = stage.world.answers(&command, ANSWER).await;
    assert_eq!(ended, AgentResponseStatus::Completed);
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["summary"], ANSWER);
    assert_eq!(done["usage"]["input_tokens"], USED.0);
    assert_eq!(done["usage"]["output_tokens"], USED.1);
    assert_eq!(stage.run_states(&item).await, ["submitted"]);
    assert_eq!(stage.counts(&item).await, (0, 0));
    stage.lets_go().await;
    let record = stage.world.uses().await.remove(0);
    assert_eq!(record.state, GuildLaunchUseState::Ended);
    stage.sending_is("healthy").await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn work_its_reviewer_sent_back_comes_again_with_what_the_reviewer_wrote() {
    const FEEDBACK: &str = "Add a table of the checks that ran.";
    let stage = Stage::open("guild_mock_review").await;
    // The keeper of the workspace looks at the work before it counts.
    let members = stage.guild.reads(KEEPER, &stage.place("/members")).await;
    let members = members["items"].as_array().cloned().unwrap_or_default();
    let keeper = members.iter().find(|member| member["subject"] == KEEPER);
    let keeper = word(keeper.unwrap(), "/id");
    let review = json!({"review": {"type": "reviewer",
        "reviewer": {"type": "member", "id": keeper}}});
    let item = stage.gives(TITLE, review).await;
    let (_, first) = stage.begins().await;
    assert!(!stage.sent.all().contains(FEEDBACK));
    stage.world.answers(&first, "First try.").await;
    stage.item_is(&item, "in_review").await;
    stage.lets_go().await;

    // The reviewer sends it back with a word on what to change.
    let open = stage.place(&format!("/asks?work_item_id={item}&state=open"));
    let asked = stage.guild.reads(KEEPER, &open).await;
    let answer = stage.place(&format!("/asks/{}/answer", word(&asked, "/items/0/id")));
    let verdict = json!({"answer": {"kind": "review", "verdict": "request_changes",
        "feedback": FEEDBACK}});
    stage
        .guild
        .does(KEEPER, Method::POST, &answer, verdict)
        .await;

    // Guild gives the work out again, and what the Agent is told now has
    // the reviewer's word in it.
    let (_, second) = stage.begins().await;
    assert_ne!(
        second.receipt.envelope.command_id,
        first.receipt.envelope.command_id
    );
    assert!(stage.sent.all().contains(FEEDBACK));
    stage.world.answers(&second, ANSWER).await;
    let again = stage.item_is(&item, "in_review").await;
    assert_eq!(again["revisions_requested"], 1);
    assert_eq!(again["result"]["summary"], ANSWER);
    assert_eq!(stage.run_states(&item).await, ["submitted", "submitted"]);
    stage.lets_go().await;

    // The reviewer takes it this time, and the work is done.
    let asked = stage.guild.reads(KEEPER, &open).await;
    let answer = stage.place(&format!("/asks/{}/answer", word(&asked, "/items/0/id")));
    let verdict = json!({"answer": {"kind": "review", "verdict": "approve"}});
    stage
        .guild
        .does(KEEPER, Method::POST, &answer, verdict)
        .await;
    assert_eq!(stage.item(&item).await["status"], "completed");
    stage.idles().await;
    assert_eq!(stage.world.uses().await.len(), 2);
    stage.sending_is("healthy").await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn a_message_that_starts_work_over_stops_the_turn_and_is_told_with_the_next_one() {
    const MESSAGE: &str = "Not like this: build the release branch.";
    let stage = Stage::open("guild_mock_restart").await;
    let item = stage.gives(TITLE, json!({})).await;
    let (_, first) = stage.begins().await;

    // The owner writes to the work and has it started over. Guild takes
    // the work back. The turn under way is stopped, and until it has
    // stopped nothing more is asked of Guild for this share.
    let guidance = stage.place(&format!("/work-items/{item}/guidance"));
    let message = json!({"text": MESSAGE, "restart": true});
    stage
        .guild
        .does(&stage.owner, Method::POST, &guidance, message)
        .await;
    stage.stops(&first, 1).await;
    stage.lets_go().await;
    assert_eq!(stage.run_states(&item).await, ["revoked"]);

    // Guild gives the work out again by itself, and the message is in
    // what the Agent is told.
    let (_, second) = stage.begins().await;
    assert!(stage.sent.all().contains(MESSAGE));
    stage.world.answers(&second, ANSWER).await;
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["summary"], ANSWER);
    assert_eq!(stage.run_states(&item).await, ["revoked", "submitted"]);
    assert_eq!(stage.counts(&item).await, (0, 1));
    stage.lets_go().await;
    stage.sending_is("healthy").await;
    stage.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the Guild program named by CMA_TEST_GUILD_MOCK"]
async fn work_whose_events_all_went_missing_is_found_by_asking_the_workspace() {
    let stage = Stage::open("guild_mock_sweep").await;
    stage.agent_is("active").await;
    // Nothing Guild sends from here on arrives.
    stage.serving.abort();
    tokio::time::sleep(STEP).await;
    let before = stage.world.database.collection::<Document>(EVENTS);
    let before = before.count_documents(doc! {}).await.unwrap();
    let item = stage.gives(TITLE, json!({})).await;
    stage.sending_is("retrying").await;
    stage.idles().await;
    assert!(stage.world.held().await.is_none());
    assert_eq!(stage.item(&item).await["status"], "queued");

    // A replica that has just started looks for the open work of each
    // workspace whose turn it is. Half an hour has passed for this one.
    let told = stage.world.database.collection::<Document>(REGISTRATIONS);
    let id = stage.world.share.share_id.as_str();
    let long_ago = mongodb::bson::DateTime::from_millis(0);
    let due = doc! {"$set": {"sweep_due": long_ago}};
    told.update_one(doc! {"_id": id}, due).await.unwrap();
    let screen = Arc::new(stage.scanner.screen());
    let launches = stage.world.process.launches.clone();
    let store = &stage.world.process.store;
    let (_, fresh) =
        crate::composition::guild_run_rounds(store, stage.client.clone(), screen, launches);
    let found = fresh.round().await;
    assert_eq!((found.attended, found.swept, found.offered), (0, 1, 1));

    let (_, command) = stage.begins().await;
    stage.world.answers(&command, ANSWER).await;
    let done = stage.item_is(&item, "completed").await;
    assert_eq!(done["result"]["summary"], ANSWER);
    let events = stage.world.database.collection::<Document>(EVENTS);
    assert_eq!(events.count_documents(doc! {}).await.unwrap(), before);
    stage.lets_go().await;
    stage.close().await;
}

#[path = "guild_launch_mock_owner_tests.rs"]
mod owner;

#[path = "guild_launch_mock_hold_tests.rs"]
mod hold;
