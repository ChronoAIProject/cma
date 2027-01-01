use super::agent_log_conversation::{conversing, row};
use super::agent_log_legacy_proof::LentStore;
use super::command_row_authority::command;
use super::played_server::{self, page, refused, take, Server};
use cma_core_store::{
    agent_commands::records,
    agent_log_codec::log_document,
    agent_log_segments::conversation::ConversationReceipt,
    conversation_receipt_replay::rules::{
        receipt_agent_holds, receipt_command_holds, receipt_record_holds,
    },
    CoreStore,
};
use layer2_core::sandbox::{
    agent_io::{AgentResponseStatus, CommandClaim, CommandDispatch},
    store::SandboxStoreError,
    AgentLogEntry, AgentLogKind, AgentOperationDelivery,
};
use mongodb::bson::{doc, Timestamp};

const HEAD: u64 = 4;
const TIME: Timestamp = Timestamp {
    time: 17,
    increment: 3,
};

fn entry(seq: u64, mode: &str) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: conversing(HEAD).id,
        seq,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::ModeChanged { mode: mode.into() },
    }
}

/// The last two rows of the log.
fn receipt() -> ConversationReceipt {
    ConversationReceipt {
        segmented: None,
        command_dispatch: None,
        agent: conversing(HEAD),
        logs: vec![entry(3, "plan"), entry(4, "work")],
    }
}

fn dispatch(fence: u64) -> CommandDispatch {
    let command = command();
    CommandDispatch {
        claim: CommandClaim {
            agent_id: command.receipt.envelope.agent_id,
            command_id: command.receipt.envelope.command_id,
            holder: "manager".into(),
            fence,
        },
        operation_sequence: 10,
        turn_sequence: 11,
        runtime_generation: 4,
        fenced_at: "2026-12-31T00:00:00Z".into(),
        delivery: AgentOperationDelivery::DispatchFenced,
    }
}

struct Fixture {
    store: LentStore,
    server: Server,
}

impl Fixture {
    async fn new() -> Self {
        let (store, server) = LentStore::played(false).await;
        Self { store, server }
    }

    /// Store the Agent for this many reads, and a log that ends with these rows.
    fn stored(&self, agents: usize, head: u64, last: [AgentLogEntry; 2]) {
        let mut server = self.server.lock().unwrap();
        for _ in 0..agents {
            server.find("agents", page(vec![row(head)]));
        }
        let rows = [entry(1, "first"), entry(2, "second")];
        let rows = rows.iter().chain(&last);
        let rows = rows.map(|entry| log_document(entry).unwrap()).collect();
        server.find("agent_log", page(rows));
    }

    async fn holds(&self, receipt: &ConversationReceipt) -> Result<bool, SandboxStoreError> {
        let core = CoreStore::new(self.store.client.database(played_server::DATABASE));
        let answer = core
            .receipt_is_stored_at(self.store.logs(), receipt, Some(TIME), |error| {
                SandboxStoreError::Corrupt(format!("command: {error}"))
            })
            .await;
        self.server.lock().unwrap().finds.clear();
        answer
    }

    /// The collections that were read. Every read belongs to the one requested snapshot.
    fn read(&self) -> Vec<String> {
        let commands = take(&self.server);
        let read = commands.iter().map(|command| {
            let concern = command.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "snapshot");
            assert_eq!(concern.get_timestamp("atClusterTime").unwrap(), TIME);
            command.get_str("find").unwrap().to_owned()
        });
        read.collect()
    }
}

#[tokio::test]
async fn a_publication_is_found_by_its_agent_and_every_row() {
    let fixture = Fixture::new().await;
    let logs = || [entry(3, "plan"), entry(4, "work")];
    fixture.stored(2, HEAD, logs());
    assert!(fixture.holds(&receipt()).await.unwrap());
    assert_eq!(fixture.read(), ["agents", "agents", "agent_log"]);

    // Another Agent and a missing one end the comparison at once.
    fixture.stored(2, HEAD + 1, logs());
    assert!(!fixture.holds(&receipt()).await.unwrap());
    assert_eq!(fixture.read(), ["agents"]);
    assert!(!fixture.holds(&receipt()).await.unwrap());
    assert_eq!(fixture.read(), ["agents"]);

    // A publication without a row has no proof.
    fixture.stored(2, HEAD, logs());
    let mut empty = receipt();
    empty.logs.clear();
    assert!(!fixture.holds(&empty).await.unwrap());
    assert_eq!(fixture.read(), ["agents"]);

    // The same place with other content is a conflict.
    fixture.stored(2, HEAD, [entry(3, "plan"), entry(4, "other")]);
    let other = fixture.holds(&receipt()).await;
    assert!(matches!(other, Err(SandboxStoreError::SequenceConflict)));
    fixture.read();

    // A publication that ends before the head of its Agent is not this one.
    fixture.stored(2, HEAD, logs());
    let mut short = receipt();
    short.logs.pop();
    assert!(!fixture.holds(&short).await.unwrap());
    fixture.read();

    for collection in ["agents", "agent_log"] {
        if collection == "agent_log" {
            let mut server = fixture.server.lock().unwrap();
            server.find("agents", page(vec![row(HEAD)]));
            server.find("agents", page(vec![row(HEAD)]));
        }
        fixture.server.lock().unwrap().find(collection, refused());
        let lost = fixture.holds(&receipt()).await;
        assert!(
            matches!(lost, Err(SandboxStoreError::Unavailable(_))),
            "{collection}"
        );
        fixture.read();
    }
}

#[tokio::test]
async fn a_dispatched_command_belongs_to_the_proof() {
    let fixture = Fixture::new().await;
    let mut publication = receipt();
    publication.command_dispatch = Some(dispatch(2));
    let mut stored = command();
    stored.status = AgentResponseStatus::InProgress;
    stored.revision = 2;
    for (fence, holds) in [(2, true), (3, false)] {
        fixture.stored(2, HEAD, [entry(3, "plan"), entry(4, "work")]);
        stored.work.dispatch = Some(dispatch(fence));
        let command = page(vec![records::document(&stored).unwrap()]);
        fixture
            .server
            .lock()
            .unwrap()
            .find("agent_commands", command);
        assert_eq!(fixture.holds(&publication).await.ok(), Some(holds));
        let read = fixture.read();
        assert_eq!(read[..2], ["agents", "agent_commands"]);
        assert_eq!(read.len(), if holds { 4 } else { 2 });
    }

    // Without its command nothing more is read.
    fixture.stored(2, HEAD, [entry(3, "plan"), entry(4, "work")]);
    assert!(!fixture.holds(&publication).await.unwrap());
    assert_eq!(fixture.read(), ["agents", "agent_commands"]);

    // A damaged command keeps the answer of its ledger.
    fixture.stored(2, HEAD, [entry(3, "plan"), entry(4, "work")]);
    let damaged = page(vec![doc! {"_id": "command-1"}]);
    fixture
        .server
        .lock()
        .unwrap()
        .find("agent_commands", damaged);
    let Err(SandboxStoreError::Corrupt(detail)) = fixture.holds(&publication).await else {
        panic!("a damaged command is no proof")
    };
    assert!(detail.starts_with("command: "), "{detail}");
}

#[test]
fn only_a_segmented_log_proves_itself() {
    assert!(receipt_agent_holds(false, true));
    assert!(!receipt_agent_holds(false, false));
    assert!(receipt_agent_holds(true, true));
    assert!(receipt_agent_holds(true, false));
}

#[test]
fn a_missing_command_proves_nothing() {
    assert!(receipt_command_holds(Some(true)));
    assert!(!receipt_command_holds(Some(false)));
    assert!(!receipt_command_holds(None));
}

#[test]
fn a_segmented_record_names_its_agent_and_its_rows() {
    assert!(receipt_record_holds(true, true));
    for (same_agent, same_rows) in [(true, false), (false, true), (false, false)] {
        assert!(!receipt_record_holds(same_agent, same_rows));
    }
}
