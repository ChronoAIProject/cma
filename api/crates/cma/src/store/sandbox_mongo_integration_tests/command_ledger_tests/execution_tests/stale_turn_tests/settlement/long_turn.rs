//! A silent turn ends whatever its log, its answer or its Sandbox holds.
use super::unclear_send::{counted_writes, reserve_stop, History, Owned};
use super::*;
use crate::sandbox::UnclearSendCheck;
use layer2_core::sandbox::{
    agent_io::AdmittedAgentCommand, AgentLogEntry, AgentOperationKind,
    MAX_DURABLE_AGENT_MESSAGE_BYTES,
};
use layer3_adapter::{ToolCall, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields};
use std::time::Instant;

/// What one page of the log returns.
const PAGE: u64 = 128;

/// A turn whose runtime reports its work and then falls silent.
struct Silent {
    case: Owned,
    check: UnclearSendCheck,
    message: AdmittedAgentCommand,
    turn: u64,
    assembly: AgentMessageAssembly,
    cursor: u64,
}

impl Silent {
    async fn begin(case: Owned) -> Self {
        let (input, writes) = counted_writes(None);
        let check = case.check(input, true).await;
        let id = case.reserve_text("long-turn", "Inspect this.").await;
        case.run(&case.worker(&check), &id).await;
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        assert_eq!(
            case.delivery().await,
            AgentOperationDelivery::WriteConfirmed
        );
        Self {
            message: case.command(&id).await,
            turn: case.agent().await.conversation.active_turn.unwrap(),
            case,
            check,
            assembly: AgentMessageAssembly::default(),
            cursor: 1,
        }
    }

    async fn report(&mut self, update: SessionUpdate) {
        self.cursor += 1;
        let source = self.case.output_at(self.cursor);
        self.case.report(&mut self.assembly, source, update).await;
    }

    /// Three rows for each call.
    async fn call_tools(&mut self, calls: usize) {
        for call in 0..calls {
            let id = format!("call-{call}");
            self.start_tool(&id).await;
            self.update_tool(&id, ToolCallStatus::Completed).await;
        }
    }

    async fn start_tool(&mut self, id: &str) {
        let call = ToolCall::new(id.to_owned(), "Read file");
        self.report(SessionUpdate::ToolCall(call)).await;
        self.update_tool(id, ToolCallStatus::InProgress).await;
    }

    async fn update_tool(&mut self, id: &str, status: ToolCallStatus) {
        let fields = ToolCallUpdateFields::new().status(status);
        let update = ToolCallUpdate::new(id.to_owned(), fields);
        self.report(SessionUpdate::ToolCallUpdate(update)).await;
    }

    /// The owner asks for a Stop, and the runtime has received it.
    async fn stop(&self) -> AdmittedAgentCommand {
        let id = reserve_stop(&self.case, &self.message, self.turn).await;
        let worker = self.case.worker(&self.check);
        self.case.run(&worker, &id).await;
        assert_eq!(
            self.case.delivery().await,
            AgentOperationDelivery::WriteConfirmed
        );
        self.case.command(&id).await
    }

    /// The longest answer that an Agent may store.
    async fn answer(&mut self) {
        const CHUNK: usize = 128 * 1024;
        for _ in 0..MAX_DURABLE_AGENT_MESSAGE_BYTES / CHUNK {
            self.report(SessionUpdate::AgentMessageChunk(ContentChunk::new(
                ContentBlock::from("a".repeat(CHUNK)),
            )))
            .await;
        }
    }

    async fn rows(&self) -> u64 {
        self.case.agent().await.conversation.last_seq - self.turn + 1
    }

    /// The runtime has ended the turn after its last output.
    fn end_in_the_runtime(&self) {
        let last = self.case.output_at(self.cursor);
        self.check.end_the_turn(&self.message, last);
    }

    /// One check after the quiet time ends the turn, exactly once.
    async fn ends(mut self, what: &str) {
        let rows = self.rows().await;
        self.end_in_the_runtime();
        let before = self.case.agent().await.conversation.last_seq;
        let started = Instant::now();
        self.check.check_at(after_the_quiet_time()).await;
        println!(
            "{what}: {rows} rows, one check took {:?}",
            started.elapsed()
        );
        self.ended(what, before).await;
    }

    async fn ended(mut self, what: &str, before: u64) {
        assert_eq!(self.check.holds(), [""; 0], "{what}");
        let agent = self.case.agent().await;
        assert_eq!(agent.status, AgentStatus::Ready, "{what}");
        assert!(agent.conversation.active_turn.is_none(), "{what}");
        let id = &self.message.receipt.envelope.command_id;
        self.case.store.reconcile_command(id).await.unwrap();
        assert_eq!(
            self.case.command(id).await.status,
            AgentResponseStatus::Failed,
            "{what}"
        );
        let written = self
            .case
            .store
            .agent_log(&agent.id, before, 100)
            .await
            .unwrap();
        let finished = self.assembly.is_empty();
        let [answer @ .., end, ready] = &written[..] else {
            panic!("{what}: {} rows after the last output", written.len());
        };
        assert_ready(ready);
        assert!(
            matches!(&end.kind, AgentLogKind::TurnFailed { turn_sequence, .. } if *turn_sequence == self.turn),
            "{what}: {:?}",
            end.kind
        );
        match answer {
            [] => assert!(finished, "{what}"),
            [entry] => {
                assert!(!finished, "{what}");
                let AgentLogKind::AgentMessage { content } = &entry.kind else {
                    panic!("{what}: the unfinished answer was not stored");
                };
                let stored = serde_json::to_string(content).unwrap().len();
                assert!(
                    stored >= MAX_DURABLE_AGENT_MESSAGE_BYTES,
                    "{what}: {stored}"
                );
            }
            more => panic!("{what}: {} rows before the end", more.len()),
        }
        // A later check finds nothing left.
        self.check.check_at(after_the_quiet_time()).await;
        assert_eq!(self.case.agent().await, agent, "{what}");
        self.case.finish().await;
    }
}

/// The end of a turn is followed by the new status of its Agent.
fn assert_ready(row: &AgentLogEntry) {
    let ready = AgentLogKind::StatusChanged {
        from: AgentStatus::Working,
        to: AgentStatus::Ready,
    };
    assert_eq!(row.kind, ready);
}

fn after_the_quiet_time() -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + 16 * 60 * 1000)
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_with_many_rows_ends() {
    for history in [History::Rows, History::Segments, History::Certified] {
        let mut silent = Silent::begin(Owned::prepare_with("stale_turn_rows", history).await).await;
        silent.call_tools(70).await;
        assert!(silent.rows().await > 200);
        Box::pin(silent.ends(&format!("{history:?}"))).await;
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_in_a_sandbox_with_long_install_commands_ends() {
    let install = vec!["i".repeat(4_096); 32];
    let (client, name) = database("stale_turn_install").await;
    let case = Owned::prepare_in(client, name, History::Rows, install).await;
    Box::pin(Silent::begin(case).await.ends("32 install commands")).await;
}

async fn longest_answer_ends(finished: bool) {
    for history in [History::Rows, History::Segments] {
        let case = Owned::prepare_with("stale_turn_answer", history).await;
        let mut silent = Silent::begin(case).await;
        silent.answer().await;
        if finished {
            silent
                .report(SessionUpdate::AvailableCommandsUpdate(
                    AvailableCommandsUpdate::new(vec![]),
                ))
                .await;
        }
        assert_eq!(silent.assembly.is_empty(), finished);
        Box::pin(silent.ends(&format!("{history:?}, finished: {finished}"))).await;
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_with_the_longest_finished_answer_ends() {
    longest_answer_ends(true).await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_with_the_longest_unfinished_answer_ends() {
    longest_answer_ends(false).await;
}

/// Lets a check read only some pages of the log.
struct PageLimit {
    client: Client,
    application: String,
}

impl PageLimit {
    async fn prepare(name: &str) -> (Owned, Self) {
        let run = uuid::Uuid::new_v4().simple();
        let application = format!("{name}-{run}");
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
        let mut options = ClientOptions::parse(uri).await.unwrap();
        options.app_name = Some(application.clone());
        let client = Client::with_options(options).unwrap();
        let database = application.replace('-', "_");
        let case = Owned::prepare_in(client.clone(), database, History::Rows, vec![]).await;
        let limit = Self {
            client,
            application,
        };
        (case, limit)
    }

    /// One check that reads this many pages. The next page fails.
    async fn check(&self, silent: &mut Silent, pages: i32) {
        let admin = self.client.database("admin");
        let log = format!("{}.agent_log", silent.case.database().name());
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"skip": pages},
                "data": {"failCommands": ["find"], "namespace": &log,
                "appName": &self.application, "errorCode": 50_i32}
            })
            .await
            .unwrap();
        silent.check.check_at(after_the_quiet_time()).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(silent.check.holds(), ["database_unavailable"]);
        assert_eq!(silent.check.calls(), (0, 0));
    }
}

/// A check that could not read the whole log keeps what it has. The next one
/// goes on from there, so every check comes closer to the end.
#[tokio::test]
#[ignore = "requires the failpoint URI of a disposable MongoDB replica set"]
async fn stale_turn_reading_goes_on_in_the_next_check() {
    let (case, limit) = PageLimit::prepare("stale-turn-pages").await;
    let mut silent = Silent::begin(case).await;
    silent.call_tools(90).await;
    assert!(silent.rows().await > 2 * PAGE);
    silent.end_in_the_runtime();
    let before = silent.case.agent().await;
    for pages in [1, 2] {
        limit.check(&mut silent, 1).await;
        let next = silent.turn + pages * PAGE;
        assert_eq!(silent.check.reads_on_from(), Some(next));
        assert_eq!(silent.case.agent().await, before);
    }
    silent.check.check_at(after_the_quiet_time()).await;
    assert_eq!(silent.check.reads_on_from(), None);
    let last = before.conversation.last_seq;
    Box::pin(silent.ended("read in three checks", last)).await;
}

/// Another worker goes on with the turn. It has read nothing, so it starts at
/// the first row and comes to the same end.
#[tokio::test]
#[ignore = "requires the failpoint URI of a disposable MongoDB replica set"]
async fn stale_turn_reading_starts_again_in_another_worker() {
    let (case, limit) = PageLimit::prepare("stale-turn-worker").await;
    let mut silent = Silent::begin(case).await;
    silent.call_tools(90).await;
    let before = silent.case.agent().await;
    let first_page = Some(silent.turn + PAGE);
    for reads_on_from in [first_page, Some(silent.turn + 2 * PAGE)] {
        limit.check(&mut silent, 1).await;
        assert_eq!(silent.check.reads_on_from(), reads_on_from);
    }
    let (input, writes) = counted_writes(None);
    silent.check = silent.case.check(input, true).await;
    assert_eq!(silent.check.reads_on_from(), None);
    limit.check(&mut silent, 1).await;
    assert_eq!(silent.check.reads_on_from(), first_page);
    assert_eq!(silent.case.agent().await, before);
    silent.end_in_the_runtime();
    silent.check.check_at(after_the_quiet_time()).await;
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    let last = before.conversation.last_seq;
    Box::pin(silent.ended("another worker", last)).await;
}

/// The last update of a tool never arrives. Without a Stop the tool holds the
/// turn. With one the proof of the runtime decides, and nothing else does.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_with_an_open_tool_ends_after_a_stop() {
    let case = Owned::prepare_with("stale_turn_open_tool", History::Rows).await;
    let mut silent = Silent::begin(case).await;
    silent.start_tool("call-open").await;
    silent.check.check_at(after_the_quiet_time()).await;
    assert_eq!(silent.check.holds(), ["tool_active"]);
    assert_eq!(silent.check.calls(), (0, 0));

    // The runtime still works on the tool. It is asked, and the turn stays.
    let stop = silent.stop().await;
    for asked in [2, 4] {
        let before = silent.case.agent().await;
        silent.check.check_at(after_the_quiet_time()).await;
        let mut holds = silent.check.holds();
        holds.sort_unstable();
        // The message waits for the Stop, and the Stop for the runtime.
        assert_eq!(holds, ["agent_control_pending", "producer_stop_pending"]);
        assert_eq!(silent.check.calls(), (0, asked));
        assert_eq!(silent.case.agent().await, before);
        // Its output is still stored while the Stop waits.
        silent.start_tool(&format!("call-{asked}")).await;
    }

    silent.end_in_the_runtime();
    let before = silent.case.agent().await.conversation.last_seq;
    silent.check.check_at(after_the_quiet_time()).await;
    let agent = silent.case.agent().await;
    assert_eq!(agent.status, AgentStatus::Ready);
    assert!(agent.conversation.active_turn.is_none());
    let store = &silent.case.store;
    let written = store.agent_log(&agent.id, before, 100).await.unwrap();
    let [stopped, end, ready] = &written[..] else {
        let kinds: Vec<_> = written.iter().map(|row| &row.kind).collect();
        panic!("rows after the last output: {kinds:?}");
    };
    // First the Stop is observed, then the turn ends.
    let observed = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: agent.conversation.operation.as_ref().unwrap().sequence,
        operation: AgentOperationKind::Interrupt,
        state: AgentOperationDelivery::ExecutionObserved,
    };
    assert_eq!(stopped.kind, observed);
    assert_ready(ready);
    assert!(
        matches!(&end.kind, AgentLogKind::TurnInterrupted { turn_sequence } if *turn_sequence == silent.turn),
        "{:?}",
        end.kind
    );
    for (command, status) in [
        (&silent.message, AgentResponseStatus::Cancelled),
        (&stop, AgentResponseStatus::Completed),
    ] {
        let id = &command.receipt.envelope.command_id;
        store.reconcile_command(id).await.unwrap();
        assert_eq!(silent.case.command(id).await.status, status);
    }
    // A later check finds nothing left.
    silent.check.check_at(after_the_quiet_time()).await;
    assert_eq!(silent.case.agent().await, agent);
    silent.case.finish().await;
}
