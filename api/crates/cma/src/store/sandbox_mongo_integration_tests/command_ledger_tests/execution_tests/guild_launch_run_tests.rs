//! Work a share takes from its Guild workspace, on a real replica set:
//! asked for under one key however many replicas take it up, put to the
//! Agent once and only after the workspace gave it, and given up only
//! when the turn it started is over.
use super::*;
use crate::store::agent_access_requests::{document, tests::approved_fixture};
use crate::store::guild_runs::COLLECTION as RUNS;
use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::{
    adopt_log_fixture, bounded_fixtures::prepare_history,
};
use cma_core_store::agent_access_requests::request_id;
use cma_trigger::guild_shares::work::{
    GuildAccessRequests as _, GuildAccessWaits, GuildEndAnswer, GuildEnding, GuildKeepAnswer,
    GuildOffered, GuildOpenWork, GuildResumeAnswer, GuildRun, GuildRunHold, GuildRunner,
    GuildScreen, GuildTakeAnswer, GuildTask, GuildTokens, GuildWait, GuildWaitOpening,
    GuildWaitStore as _, GuildWorkDesk, StoredTurns, ACCESS_WAIT_SECONDS,
};
use layer2_core::sandbox::{agent_access_tool::AgentAccessProposal, AgentLogKind};
use layer3_adapter::{ContentBlock, ContentChunk, ConversationUsage, SessionUpdate};
use std::sync::atomic::AtomicBool;

const GUILD_AGENT: &str = "agt_guild_1";
const ITEM: &str = "wki_1";
const RUN: &str = "run_1";
const ANSWER: &str = "The build passes.";
/// What the Agent's turn used, as the workspace is to hear it.
const USED: (u64, u64) = (1_200, 340);

/// A workspace that gives the work once it is told to, counts it as held
/// whenever it is told so, and remembers everything it heard.
#[derive(Default)]
struct Desk {
    gives: AtomicBool,
    /// What the workspace has on record of earlier attempts.
    before: Mutex<GuildTask>,
    heard: Mutex<Vec<String>>,
}

impl Desk {
    /// What it heard since this was last read.
    fn heard(&self) -> Vec<String> {
        std::mem::take(&mut *self.heard.lock().unwrap())
    }

    fn hear(&self, said: String) {
        self.heard.lock().unwrap().push(said);
    }
}

#[async_trait::async_trait]
impl GuildWorkDesk for Desk {
    async fn take(&self, run: &GuildRun) -> GuildTakeAnswer {
        let (item, agent, under) = (&run.work_item_id, &run.agent_ref, &run.ask_key);
        self.hear(format!("take {item} as {agent} under {under}"));
        if !self.gives.load(Ordering::SeqCst) {
            return GuildTakeAnswer::Later(None);
        }
        let task = GuildTask {
            title: "Nightly build".into(),
            goal: "Say whether the build passes.".into(),
            acceptance: vec!["Each check is named.".into()],
            ..self.before.lock().unwrap().clone()
        };
        GuildTakeAnswer::Taken {
            hold: GuildRunHold {
                run_id: format!("run_{}", task.earlier.len() + 1),
                fence: 7,
            },
            task: Box::new(task),
        }
    }

    async fn keep(&self, _: &GuildRun, progress: &'static str) -> GuildKeepAnswer {
        self.hear(format!("keep {progress}"));
        GuildKeepAnswer::Kept
    }

    async fn end(
        &self,
        run: &GuildRun,
        _: &str,
        ending: &GuildEnding,
        used: Option<GuildTokens>,
    ) -> GuildEndAnswer {
        let fence = run.hold.as_ref().map(|hold| hold.fence);
        let used = used.map(|used| (used.input, used.output));
        let said = match ending {
            GuildEnding::Done { answer } => {
                format!("done under {fence:?} using {used:?}: {answer}")
            }
            other => other.kind().to_owned(),
        };
        self.hear(said);
        GuildEndAnswer::Accepted
    }

    async fn resume(&self, wait: &GuildWait, _: &str, note: &'static str) -> GuildResumeAnswer {
        self.hear(format!("resume {} {note}", wait.work.run_id));
        GuildResumeAnswer::Resumed
    }

    async fn stopped(&self, _: &str) -> Option<bool> {
        Some(false)
    }

    async fn open_work(&self, _: &str, _: Option<&str>) -> Option<GuildOpenWork> {
        None
    }
}

/// Finds nothing to take out of any text.
struct Plain;

#[async_trait::async_trait]
impl GuildScreen for Plain {
    async fn screened(&self, text: &str) -> Option<String> {
        Some(text.to_owned())
    }
}

impl Process {
    /// The rounds as this process runs them, over its own handles. With
    /// `begin`, work may begin to wait for access.
    fn runner(&self, desk: &Arc<Desk>, begin: bool) -> GuildRunner {
        let turns = StoredTurns {
            agents: self.store.clone(),
            logs: self.store.clone(),
        };
        GuildRunner::new(
            Arc::new(self.store.guild_runs()),
            desk.clone(),
            self.launches.clone(),
            Arc::new(turns),
            Arc::new(Plain),
            Arc::new(self.store.guild_registrations()),
            GuildAccessWaits {
                begin,
                requests: self.store.clone(),
                waits: Arc::new(self.store.guild_waits()),
            },
        )
    }
}

impl World {
    async fn held(&self) -> Option<Document> {
        let rows = self.database.collection::<Document>(RUNS);
        let id = self.share.share_id.as_str();
        rows.find_one(doc! {"_id": id}).await.unwrap()
    }

    /// Makes the share's record due, as time alone would, and with
    /// `telling` the next time the workspace is to hear of the work too.
    async fn due(&self, telling: bool) {
        let long_ago = mongodb::bson::DateTime::from_millis(0);
        let mut set = doc! {"due_at": long_ago};
        if telling {
            set.insert("keep_due", long_ago);
        }
        let id = self.share.share_id.as_str();
        self.write(RUNS, id, doc! {"$set": set}).await;
    }

    /// The Agent says `text`, what its turn used is counted, and the turn
    /// ends by itself.
    async fn answers(&self, command: &AdmittedAgentCommand, text: &str) -> AgentResponseStatus {
        let store = &self.process.store;
        let generation = self.agent_now().await.conversation.runtime_generation;
        let recorder = DurableAgentUpdateRecorder::new(store.clone());
        let mut assembly = AgentMessageAssembly::default();
        let said = SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::from(text)));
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
        for update in [
            ConversationUpdate::Said(said),
            ConversationUpdate::Usage(used),
            ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
        ] {
            let at = layer2_core::now_rfc3339();
            recorder
                .record_update(
                    &self.agent.id,
                    generation.unwrap(),
                    &mut assembly,
                    &update,
                    at,
                )
                .await
                .unwrap();
        }
        let id = &command.receipt.envelope.command_id;
        store.reconcile_command(id).await.unwrap().status
    }
}

/// Carries one piece of work from the offer to its end, and gives what
/// the workspace heard of that end. `in_parts` keeps the Agent's record
/// in the form that has an index of its turns; without it the record
/// stays in the older form, which is read row by row. The first runs with
/// waiting for access switched on, the second with it off.
async fn carried(prefix: &str, in_parts: bool) -> Vec<String> {
    let world = World::new(prefix, limits(5, 20)).await;
    crate::store::prepare_guild_runs_for_test(&world.database).await;
    if in_parts {
        // A record is taken up in parts from a whole history. The one
        // this world's Agent starts with is cut short on purpose.
        let store = MongoSandboxStore::open(&world.client, &world.name).await;
        prepare_history(store.unwrap(), world.agent_now().await, 6).await;
    }
    let desk = Arc::new(Desk::default());
    let replica = world.restarted(world.policy).await;
    let (one, two) = (
        world.process.runner(&desk, in_parts),
        replica.runner(&desk, in_parts),
    );
    let share = &world.share.share_id;

    // Two replicas take up the same offer: one record, and nothing asked.
    let (first, second) = tokio::join!(
        one.offer(share, WORKSPACE, GUILD_AGENT, ITEM),
        two.offer(share, WORKSPACE, GUILD_AGENT, ITEM)
    );
    let offered = [first.unwrap(), second.unwrap()];
    let asking = |offered: &&GuildOffered| **offered == GuildOffered::Asking;
    assert_eq!(offered.iter().filter(asking).count(), 1, "{offered:?}");
    assert!(offered.contains(&GuildOffered::Occupied), "{offered:?}");
    assert!(desk.heard().is_empty());

    // The workspace does not give the work yet. It is asked by whichever
    // replica holds the record, under the one key the record holds, and
    // nothing is put to the Agent.
    let (first, second) = tokio::join!(one.round(), two.round());
    assert_eq!(first.attended + second.attended, 1, "{first:?} {second:?}");
    world.due(false).await;
    assert_eq!(two.round().await.attended, 1);
    let asked = desk.heard();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0], asked[1]);
    let asking = format!("take {ITEM} as {GUILD_AGENT} under cma-");
    assert!(asked[0].starts_with(&asking));
    assert!(world.use_rows().await.is_empty());
    assert_eq!(world.commands().await, 0);
    let held = world.held().await.unwrap();
    assert_eq!(held.get_str("phase").ok(), Some("claiming"));
    assert!(held.get_str("run_id").is_err());

    // It gives the work. Both replicas go on at once, and the work is put
    // to the Agent once, under the workspace's id for it.
    desk.gives.store(true, Ordering::SeqCst);
    world.due(false).await;
    let (first, second) = tokio::join!(one.round(), two.round());
    assert_eq!(first.taken + second.taken, 1, "{first:?} {second:?}");
    assert_eq!(first.started + second.started, 1, "{first:?} {second:?}");
    let rows = world.use_rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get_str("use_key").ok(), Some(RUN));
    assert_eq!(world.commands().await, 1);
    let held = world.held().await.unwrap();
    assert_eq!(held.get_str("phase").ok(), Some("held"));
    assert_eq!(held.get_str("run_id").ok(), Some(RUN));
    assert_eq!(held.get_i64("fence").ok(), Some(7));
    // The record names nobody, and holds nothing of the task. It says that
    // the work can wait for access only where that is switched on, and has
    // the shape it had before anywhere else.
    let mut fields: Vec<_> = held.keys().map(String::as_str).collect();
    fields.sort_unstable();
    let mut expected = vec![
        "_id",
        "agent_ref",
        "ask_key",
        "asked_at",
        "attempts",
        "claim",
        "document_schema_version",
        "due_at",
        "expire_at",
        "fence",
        "guild_workspace_id",
        "held_from",
        "keep_due",
        "lease_until",
        "phase",
        "run_id",
        "taken_at",
        "work_item_id",
    ];
    if in_parts {
        expected.insert(5, "can_wait");
    }
    assert_eq!(fields, expected);
    assert_eq!(desk.heard().len(), 1);

    // Taken up again, by either replica, it starts nothing more. While
    // the command waits the workspace hears only that the work is held.
    world.due(true).await;
    let (first, second) = tokio::join!(one.round(), two.round());
    assert_eq!(first.started + second.started, 0);
    assert_eq!(world.commands().await, 1);
    assert_eq!(desk.heard(), ["keep queued"]);
    let record = world.uses().await.remove(0);
    assert_eq!(record.state, GuildLaunchUseState::Admitted);
    let waiting = world.command(&record).await;
    assert!(world.grant.admits(&waiting.receipt.envelope));

    // The turn begins, the Agent answers, and still nothing but that the
    // work is held leaves: the turn is not over.
    world.process.work("replica-one", &waiting).await;
    if in_parts {
        let kind = AgentLogKind::ModeChanged {
            mode: "fixture".into(),
        };
        adopt_log_fixture(&world.process.store, &world.agent_now().await, kind).await;
    }
    let command = world.command(&record).await;
    assert_eq!(command.status, AgentResponseStatus::InProgress);
    world.due(true).await;
    two.round().await;
    assert_eq!(desk.heard(), ["keep working"]);
    assert_eq!(world.counted().await, (1, 1));

    // The turn ends by itself. The workspace is told so once, under the
    // number it gave with the work, and the record of the work goes.
    let ended = world.answers(&command, ANSWER).await;
    assert_eq!(ended, AgentResponseStatus::Completed);
    let mut heard = Vec::new();
    for _ in 0..30 {
        world.due(false).await;
        one.round().await;
        heard.extend(desk.heard());
        if world.held().await.is_none() {
            break;
        }
        // What the turn used may still be written, and is waited for.
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(world.held().await, None);
    let record = world.uses().await.remove(0);
    assert_eq!(record.state, GuildLaunchUseState::Ended);
    // One command and one start, from the first asking to the end.
    assert_eq!(world.commands().await, 1);
    assert_eq!(world.counted().await, (1, 1));
    // A round with no record asks the workspace nothing.
    assert_eq!(two.round().await.attended, 0);
    assert!(desk.heard().is_empty());
    world.discard().await;
    heard
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn work_a_workspace_gave_starts_one_turn_and_is_given_up_once_that_turn_is_over() {
    // The workspace is told the Agent's last words and what the turn
    // used.
    let heard = carried("guild_run", true).await;
    assert_eq!(heard, [told()]);
}

/// The one thing the workspace hears of work the Agent finished.
fn told() -> String {
    format!("done under Some(7) using {:?}: {ANSWER}", Some(USED))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn work_whose_answer_is_kept_in_the_older_form_is_given_up_with_the_same_answer() {
    // Most records are kept this way. The workspace is told the same.
    let heard = carried("guild_run_older", false).await;
    assert_eq!(heard, [told()]);
}

/// A request of this world's Agent that its owner has not decided.
async fn undecided(world: &World) -> Document {
    let (client, name, store, first) = approved_fixture().await;
    let proposal = AgentAccessProposal {
        retry_of: None,
        request_key: "undecided".into(),
        services: vec!["calendar".into()],
        reason: "Read the calendar".into(),
    };
    let asked = store.request_agent_access(first.requester.clone(), proposal);
    let mut record = asked.await.unwrap();
    client.database(&name).drop().await.unwrap();
    record.requester.agent_id = world.agent.id.clone();
    record.requester.owner = world.agent.owner.clone();
    record.requester.sandbox_id = world.parent.id.clone();
    record.requester.creation.agent_id = world.agent.id.clone();
    record.requester.creation.sandbox_id = world.parent.id.clone();
    record.id = request_id(&record.requester, "undecided").unwrap();
    let row = document(&record).unwrap();
    let rows = &world.process.store.agent_access_requests;
    rows.insert_one(row.clone()).await.unwrap();
    row
}

/// Work that waits is not started before the owner's decision. A person
/// in the workspace can let it go on, and the Agent then has the services
/// it had, with the request as open as before.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn work_a_person_let_go_on_gives_its_agent_no_service() {
    let world = World::new("guild_run_let_go", limits(5, 20)).await;
    crate::store::prepare_guild_runs_for_test(&world.database).await;
    let request = undecided(&world).await;
    let id = request.get_str("_id").unwrap().to_owned();
    let store = &world.process.store;
    let opening = GuildWaitOpening {
        share_id: world.share.share_id.clone(),
        guild_workspace_id: WORKSPACE.into(),
        agent_ref: GUILD_AGENT.into(),
        work_item_id: ITEM.into(),
        run_id: RUN.into(),
        requests: vec![id.clone()],
    };
    let asked = store.standing(&world.share.share_id, std::slice::from_ref(&id));
    let until = asked.await.unwrap()[0].asked_at + ACCESS_WAIT_SECONDS;
    store.guild_waits().open(&opening, until).await.unwrap();
    let services = |parent: Sandbox| (parent.credential.effective_reaches(), parent.credential);
    let had = services(world.parent_now().await);
    let share = &world.share.share_id;
    let desk = Arc::new(Desk::default());
    desk.gives.store(true, Ordering::SeqCst);
    let runner = world.process.runner(&desk, true);

    // The workspace knows nothing of the wait and gives the work again.
    desk.before.lock().unwrap().earlier = vec![RUN.into()];
    let offered = runner.offer(share, WORKSPACE, GUILD_AGENT, ITEM).await;
    assert_eq!(offered, Ok(GuildOffered::Asking));
    let mut heard = Vec::new();
    for _ in 0..5 {
        assert_eq!(runner.round().await.started, 0);
        heard.extend(desk.heard());
        if world.held().await.is_none() {
            break;
        }
        world.due(false).await;
    }
    assert_eq!(heard.len(), 2, "{heard:?}");
    assert_eq!(heard[1], "waiting_for_access");
    // Waited for again, the request adds no time to the longest wait.
    let again = store.guild_waits().of(share, &["run_2".to_owned()]).await;
    assert_eq!(again.unwrap().unwrap().until, until);
    assert_eq!(world.held().await, None);
    assert_eq!(world.commands().await, 0);

    // It has the wait on record, and a person there lets the work go on.
    {
        let mut before = desk.before.lock().unwrap();
        before.earlier.push("run_2".into());
        before.waited_for = vec![id.clone()];
    }
    let offered = runner.offer(share, WORKSPACE, GUILD_AGENT, ITEM).await;
    assert_eq!(offered, Ok(GuildOffered::Asking));
    assert_eq!(runner.round().await.started, 1);
    assert_eq!(world.commands().await, 1);
    let record = world.uses().await.remove(0);
    assert_eq!(record.use_key, "run_3");
    let command = world.command(&record).await;
    world.process.work("replica-one", &command).await;
    let command = world.command(&record).await;
    assert_eq!(command.status, AgentResponseStatus::InProgress);
    let said = format!("{:?}", command.receipt.envelope.command);
    assert!(said.contains("has no answer from its owner"), "{said}");

    // The turn is at work, and nothing of what the Agent can reach moved.
    assert_eq!(services(world.parent_now().await), had);
    let rows = &store.agent_access_requests;
    let all = doc! {"record.requester.agent_id": world.agent.id.as_str()};
    assert_eq!(rows.count_documents(all).await.unwrap(), 1);
    let now = rows.find_one(doc! {"_id": &id}).await.unwrap();
    assert_eq!(now, Some(request));
    world.discard().await;
}

#[path = "guild_launch_secret_tests.rs"]
mod secrets;
