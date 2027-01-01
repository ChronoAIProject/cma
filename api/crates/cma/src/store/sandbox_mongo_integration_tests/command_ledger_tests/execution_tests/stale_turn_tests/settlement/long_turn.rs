//! A silent turn ends whatever its log, its answer or its Sandbox holds.
use super::unclear_send::{counted_writes, History, Owned};
use super::*;
use crate::sandbox::UnclearSendCheck;
use layer2_core::sandbox::{
    agent_io::AdmittedAgentCommand, AgentLogEntry, MAX_DURABLE_AGENT_MESSAGE_BYTES,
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
            self.report(SessionUpdate::ToolCall(ToolCall::new(
                id.clone(),
                "Read file",
            )))
            .await;
            for status in [ToolCallStatus::InProgress, ToolCallStatus::Completed] {
                let fields = ToolCallUpdateFields::new().status(status);
                self.report(SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                    id.clone(),
                    fields,
                )))
                .await;
            }
        }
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

/// A check that could not read the whole log keeps what it has. The next one
/// goes on from there, so every check comes closer to the end.
#[tokio::test]
#[ignore = "requires the failpoint URI of a disposable MongoDB replica set"]
async fn stale_turn_reading_goes_on_in_the_next_check() {
    let application = format!("stale-turn-pages-{}", uuid::Uuid::new_v4().simple());
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(application.clone());
    let client = Client::with_options(options).unwrap();
    let name = format!("stale_turn_pages_{}", uuid::Uuid::new_v4().simple());
    let case = Owned::prepare_in(client.clone(), name, History::Rows, vec![]).await;
    let mut silent = Silent::begin(case).await;
    silent.call_tools(90).await;
    assert!(silent.rows().await > 2 * PAGE);
    silent.end_in_the_runtime();
    let before = silent.case.agent().await;
    let admin = client.database("admin");
    let log = format!("{}.agent_log", silent.case.database().name());
    for pages in [1, 2] {
        // The first page of this check is read, and the next one fails.
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"skip": 1_i32},
                "data": {"failCommands": ["find"], "namespace": &log,
                "appName": &application, "errorCode": 50_i32}
            })
            .await
            .unwrap();
        silent.check.check_at(after_the_quiet_time()).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(silent.check.holds(), ["database_unavailable"]);
        let next = silent.turn + pages * PAGE;
        assert_eq!(silent.check.reads_on_from(), Some(next));
        assert_eq!(silent.check.calls(), (0, 0));
        assert_eq!(silent.case.agent().await, before);
    }
    silent.check.check_at(after_the_quiet_time()).await;
    assert_eq!(silent.check.reads_on_from(), None);
    let last = before.conversation.last_seq;
    Box::pin(silent.ended("read in three checks", last)).await;
}
