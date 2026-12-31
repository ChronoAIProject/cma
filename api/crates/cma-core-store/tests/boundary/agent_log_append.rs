use super::{
    agent_log_legacy_proof::PlainScan,
    agent_startup_projection::{starting, StartedStore},
    scripted_server::{accepted, failure, found, matched, server, Commands},
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{log_store::SegmentLogStore, TransactionLogError},
    agent_log_storage::{
        append::{append, append_in_transaction, rules::*, unsent, Appended},
        append_readback::CompleteLogReader,
        complete_scan::{CompleteLogAudit, IntegrityFailurePolicy},
        legacy_proof::{LegacyProofStore, LogVisit},
        parse_integrity,
        scan::CompleteScan,
        scan_options::ScanOptions,
        semantic_audit::SemanticAuditTerminal,
        summary::LogSummary,
    },
    conversation_checkpoint_storage::{read, FIELD},
    sandbox_storage::agent_records::agent_document,
};
use cma_kit_mongo::transactions::CommitResolution;
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        store::{AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentLogCheckpoint, AgentLogEntry, AgentLogKind, AgentUpdateOutcome,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, serialize_to_bson, Document, Timestamp},
    error::Error,
    ClientSession, Collection,
};

const TIME: &str = "2026-12-31T00:00:00Z";
const ANSWERED: Timestamp = Timestamp {
    time: 7,
    increment: 1,
};

fn message() -> AgentLogKind {
    AgentLogKind::AgentMessage {
        content: "answer".into(),
    }
}

/// The rows of an Agent whose log holds only its creation, and the answers to the writes.
#[derive(Clone)]
struct Server {
    agent: Agent,
    created: AgentLogEntry,
    row: Option<Document>,
    /// The Agent is stored in another version.
    other_version: bool,
    log: Option<Document>,
    advanced: i32,
    insert: Document,
    commit: Document,
}

impl Server {
    fn new() -> Self {
        let (claim, _, created) = starting();
        Self {
            row: Some(agent_document(&claim.agent).unwrap()),
            agent: claim.agent,
            other_version: false,
            log: Some(log_document(&created).unwrap()),
            created,
            advanced: 1,
            insert: doc! {"ok": 1, "n": 1},
            commit: accepted(),
        }
    }

    async fn start(&self) -> (StartedStore, Commands) {
        let answers = self.clone();
        let (client, commands) = server(move |name, command| {
            let mut reply = match name {
                "find" => found(answers.find(command)),
                "update" => matched(answers.advanced),
                "insert" => answers.insert.clone(),
                "commitTransaction" => answers.commit.clone(),
                _ => accepted(),
            };
            reply.insert("operationTime", ANSWERED);
            reply
        })
        .await;
        (StartedStore::on(client), commands)
    }

    fn find(&self, command: &Document) -> Option<Document> {
        match command.get_str("find").unwrap() {
            "agents" if command.contains_key("projection") => {
                let id = doc! {"_id": self.agent.id.as_str()};
                self.other_version.then_some(id)
            }
            "agents" => self.row.clone(),
            "agent_log" => self.log.clone(),
            other => panic!("{other} is not read"),
        }
    }
}

/// The reads and writes with their collection, and the end of the transaction.
fn trace(commands: &Commands) -> Vec<String> {
    let commands = commands.lock().unwrap();
    let step = |command: &Document| {
        let (name, on) = command.iter().next()?;
        match name.as_str() {
            "find" | "update" | "insert" => Some(format!("{name} {}", on.as_str()?)),
            "commitTransaction" | "abortTransaction" => Some(name.clone()),
            _ => None,
        }
    };
    commands.iter().filter_map(step).collect()
}

fn count(commands: &Commands, step: &str) -> usize {
    trace(commands).iter().filter(|seen| *seen == step).count()
}

/// What the application's proof of the log says.
#[derive(Clone, Copy)]
enum Proof {
    Missing,
    WithoutCheckpoint,
    Complete,
}

struct Audit<'a> {
    store: &'a StartedStore,
    created: &'a AgentLogEntry,
    proof: Proof,
}

impl CompleteScan for PlainScan {
    async fn checkpoint(&mut self) {}
}

impl SemanticAuditTerminal for Audit<'_> {
    fn abort<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        Box::pin(async { self.store.base.effect("abort") })
    }
    fn quarantine<'a>(&'a self, _: &'a Document) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async {
            self.store.base.effect("quarantine");
            Ok(())
        })
    }
}

impl CompleteLogAudit for Audit<'_> {
    type Observation = PlainScan;

    fn agents(&self) -> &Collection<Document> {
        self.store.agents()
    }
    fn source(&self) -> &Collection<Document> {
        self.store.agent_log()
    }
    fn scan_options(&self, snapshot: bool) -> ScanOptions {
        assert!(!snapshot, "the scan reads in the transaction of its append");
        ScanOptions::new(snapshot, false)
    }
    fn batch_size(&self) -> Option<u32> {
        None
    }
    fn begin_scan(&self) -> PlainScan {
        PlainScan
    }
    fn hash_head(&self) -> fn(&[u8]) -> [u8; 32] {
        self.store.hash_head()
    }
    fn validate_summary<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a Document,
        _: &'a mut ClientSession,
        _: bool,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async {
            self.store.base.effect("validate");
            Ok(())
        })
    }
    fn trusted_summary<'a>(
        &'a self,
        agent: &'a Agent,
        _: &'a Document,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<LogSummary>, TransactionLogError>> {
        Box::pin(async move {
            let checkpoint =
                AgentLogCheckpoint::from_entries(agent, std::slice::from_ref(self.created))?;
            let summary = LogSummary {
                entry_count: 1,
                encoded_bytes: 100,
                ..LogSummary::default()
            };
            Ok(match self.proof {
                Proof::Missing => None,
                Proof::WithoutCheckpoint => Some(summary),
                Proof::Complete => Some(summary.with_semantic(checkpoint)),
            })
        })
    }
}

impl CompleteLogReader for StartedStore {
    fn scan_complete<'a>(
        &'a self,
        _: bool,
        _: &'a AgentId,
        _: u64,
        _: &'a mut ClientSession,
        _: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        unreachable!("an absent Agent has no log")
    }

    fn scan_in_transaction<'a>(
        &'a self,
        _: bool,
        _: &'a AgentId,
        _: u64,
        _: &'a mut ClientSession,
        _: IntegrityFailurePolicy,
        _: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        unreachable!("an absent Agent has no log")
    }
}

/// Note the Agent and the entry that ask for suggestions.
fn enqueue<'a>(
    store: &'a StartedStore,
    agent: &'a Agent,
    logs: &'a [AgentLogEntry],
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>> {
    Box::pin(async move {
        assert_eq!((&logs[0].agent_id, logs[0].seq), (&agent.id, 2));
        store.base.effect("suggest");
        Ok(())
    })
}

/// The application runs an append on another task.
fn sendable<T: Send>(value: T) -> T {
    value
}

struct Run {
    ended: Result<Appended, SandboxStoreError>,
    commands: Commands,
    effects: Vec<&'static str>,
}

async fn run(server: &Server, proof: Proof, kind: &AgentLogKind) -> Run {
    let (store, commands) = server.start().await;
    let audit = Audit {
        store: &store,
        created: &server.created,
        proof,
    };
    let appended = append(&store, &audit, &server.agent.id, TIME, kind, enqueue);
    let ended = sendable(appended).await;
    let effects = store.base.effects();
    Run {
        ended,
        commands,
        effects,
    }
}

const WRITTEN: [&str; 3] = ["find agents", "update agents", "insert agent_log"];

fn unavailable(run: &Run) -> &str {
    match &run.ended {
        Err(SandboxStoreError::Unavailable(text)) => text,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn only_an_absent_agent_is_missing() {
    let answers = AbsentAgent {
        other_version: 4,
        missing: 5,
    };
    assert_eq!(absent_refusal(true, answers), 4);
    assert_eq!(absent_refusal(false, answers), 5);

    for (other_version, refusal) in [
        (true, SandboxStoreError::SequenceConflict),
        (false, SandboxStoreError::NotFound),
    ] {
        let server = Server {
            row: None,
            other_version,
            ..Server::new()
        };
        let run = run(&server, Proof::Complete, &message()).await;
        assert_eq!(run.ended.err(), Some(refusal));
        let steps = ["find agents", "find agents", "abortTransaction"];
        assert_eq!(trace(&run.commands), steps);
    }
}

#[tokio::test]
async fn an_append_repeats_only_what_kept_nothing() {
    let end = |attempted, passing| append_end::<u8, u8, u8, u8>(attempted, |_| passing);
    let sent = |commit, at| end(Attempted::Sent(7, commit, at), true);
    assert_eq!(end(Attempted::Refused(1), true), AppendEnd::Refuse(1));
    assert_eq!(end(Attempted::Failed(2), true), AppendEnd::Again(2));
    assert_eq!(end(Attempted::Failed(2), false), AppendEnd::Unavailable(2));
    let committed = sent(CommitResolution::Committed, Some(9));
    assert_eq!(committed, AppendEnd::Stored(7));
    let again = sent(CommitResolution::Retry(3), Some(9));
    assert_eq!(again, AppendEnd::Again(3));
    let unknown = sent(CommitResolution::Unknown(3), Some(9));
    assert_eq!(unknown, AppendEnd::ReadBack(7, 9, 3));
    let untimed = sent(CommitResolution::Unknown(3), None);
    assert_eq!(untimed, AppendEnd::Untimed(3));
    let failed = sent(CommitResolution::Failed(3), Some(9));
    assert_eq!(failed, AppendEnd::Unavailable(3));

    let refused = |label: &str| {
        let mut reply = failure(1, false);
        reply.insert("errorLabels", vec![label]);
        reply
    };
    let ended = async |commit| {
        let server = Server {
            commit,
            ..Server::new()
        };
        run(&server, Proof::Complete, &message()).await
    };
    let stored = ended(accepted()).await;
    assert!(matches!(stored.ended, Ok(Appended::Stored(entry)) if entry.seq == 2));
    let mut steps = WRITTEN.to_vec();
    steps.push("commitTransaction");
    assert_eq!(trace(&stored.commands), steps);

    let again = ended(refused("TransientTransactionError")).await;
    let text = unavailable(&again);
    assert!(text.starts_with("agent log transaction exhausted its retry budget: "));
    assert!(text.contains("fixture"), "{text}");
    assert_eq!(count(&again.commands, "insert agent_log"), 5);

    let failed = ended(failure(1, false)).await;
    assert!(unavailable(&failed).contains("fixture"));
    assert_eq!(count(&failed.commands, "insert agent_log"), 1);

    // An unknown commit starts no other attempt. It is read back at the time of its last answer.
    let unknown = ended(refused("UnknownTransactionCommitResult")).await;
    assert_eq!(count(&unknown.commands, "insert agent_log"), 1);
    let Ok(Appended::Unknown(unknown)) = unknown.ended else {
        panic!("{:?}", unknown.ended)
    };
    assert_eq!((unknown.entry.seq, unknown.at), (2, ANSWERED));
    let absent = Server {
        row: None,
        ..Server::new()
    };
    let (store, _) = absent.start().await;
    let text = format!("agent log commit remained unknown: {}", unknown.error);
    assert_eq!(
        unknown.read_back(&store, false).await,
        Err(SandboxStoreError::Unavailable(text))
    );
}

#[test]
fn an_attempt_without_a_commit_keeps_its_error() {
    let refused = unsent(TransactionLogError::Domain(SandboxStoreError::NotFound));
    assert!(matches!(
        refused,
        Attempted::Refused(SandboxStoreError::NotFound)
    ));
    let error = Error::custom("fixture".to_owned());
    let Attempted::Failed(kept) = unsent(TransactionLogError::Driver(error)) else {
        panic!("a driver error is no refusal")
    };
    assert_eq!(kept.get_custom::<String>().unwrap(), "fixture");
}

#[tokio::test]
async fn an_append_writes_above_exactly_the_head_it_read() {
    let server = Server::new();
    let id = &server.agent.id;
    let entry = AgentLogEntry {
        agent_id: id.clone(),
        seq: 2,
        appended_at: TIME.into(),
        kind: message(),
    };
    for (proof, reads, effects) in [
        (Proof::Complete, 1, &[][..]),
        (Proof::Missing, 2, &["validate"][..]),
    ] {
        let run = run(&server, proof, &entry.kind).await;
        assert!(matches!(&run.ended, Ok(Appended::Stored(stored)) if *stored == entry));
        assert_eq!(count(&run.commands, "find agents"), reads);
        assert_eq!(count(&run.commands, "find agent_log"), reads - 1);
        assert_eq!(run.effects, effects);

        let commands = run.commands.lock().unwrap();
        let sent = |name: &str, field: &str| {
            let command = commands.iter().find(|command| command.contains_key(name));
            let rows = command.unwrap().get_array(field).unwrap();
            assert_eq!(rows.len(), 1);
            rows[0].as_document().unwrap().clone()
        };
        assert_eq!(sent("insert", "documents"), log_document(&entry).unwrap());
        let update = sent("update", "updates");
        let head = doc! {
            "_id": id.as_str(), "document_schema_version": 1_i64, "last_seq": 1_i64,
            "record.conversation.last_seq": 1_i64, "channel_history_seal": {"$exists": false},
        };
        assert_eq!(update.get_document("q").unwrap(), &head);
        let change = update.get_document("u").unwrap();
        let fields = change.get_document("$set").unwrap();
        assert_eq!(fields.get_i64("last_seq").unwrap(), 2);
        assert_eq!(fields.get_i64("record.conversation.last_seq").unwrap(), 2);
        assert_eq!(fields.len(), 3, "a reply carries no message checkpoint");
        let proof = parse_integrity(fields).unwrap().unwrap();
        assert_eq!((proof.head_seq, proof.semantic.through_seq), (2, 2));
        assert_eq!(proof.bound_agent_revision, server.agent.revision);
    }

    // A moved head and a sealed history match no row. Nothing is inserted.
    let moved = Server {
        advanced: 0,
        ..server.clone()
    };
    let run_moved = run(&moved, Proof::Complete, &entry.kind).await;
    let conflict = Some(SandboxStoreError::SequenceConflict);
    assert_eq!(run_moved.ended.err(), conflict);
    let steps = ["find agents", "update agents", "abortTransaction"];
    assert_eq!(trace(&run_moved.commands), steps);

    // A taken log position is a conflict. Another failed insert is the driver's own error.
    let write_error = |code: i32| {
        let error = doc! {"index": 0, "code": code, "errmsg": "fixture"};
        doc! {"ok": 1, "n": 0, "writeErrors": [error]}
    };
    for (code, taken) in [(11000, true), (121, false)] {
        let refused = Server {
            insert: write_error(code),
            ..server.clone()
        };
        let run = run(&refused, Proof::Complete, &entry.kind).await;
        if taken {
            assert_eq!(run.ended.as_ref().err(), conflict.as_ref());
        } else {
            assert!(unavailable(&run).contains("fixture"));
        }
        assert_eq!(count(&run.commands, "commitTransaction"), 0);
        assert_eq!(count(&run.commands, "abortTransaction"), 1);
    }

    let bare = run(&server, Proof::WithoutCheckpoint, &entry.kind).await;
    assert!(matches!(bare.ended, Err(SandboxStoreError::Corrupt(_))));
    let damaged = Server {
        log: None,
        ..server.clone()
    };
    let run = run(&damaged, Proof::Missing, &entry.kind).await;
    assert!(run.ended.is_err());
    assert_eq!(run.effects, ["validate", "abort", "quarantine"]);
    assert_eq!(count(&run.commands, "update agents"), 0);
}

#[tokio::test]
async fn a_completed_turn_queues_its_suggestions_before_the_commit() {
    let server = Server::new();
    let completed = AgentLogKind::TurnCompleted { turn_sequence: 1 };
    let run = run(&server, Proof::Complete, &completed).await;
    assert!(matches!(run.ended, Ok(Appended::Stored(_))));
    assert_eq!(run.effects, ["suggest"]);
    let mut steps = WRITTEN.to_vec();
    steps.extend(["find agents", "commitTransaction"]);
    assert_eq!(trace(&run.commands), steps);
}

#[tokio::test]
async fn every_event_but_a_reply_carries_the_stored_checkpoint() {
    // The checkpoint of another conversation does not move, so it is stored again as it was.
    let stored = AgentMessageCheckpoint {
        version: 1,
        update_id: "93111111-1111-4111-8111-111111111112".into(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: "fixture-conversation".into(),
        runtime_generation: 8,
        active_turn: None,
        after_seq: 7,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        },
        output: None,
    };
    let mut server = Server::new();
    let row = server.row.as_mut().unwrap();
    row.insert(FIELD, serialize_to_bson(&stored).unwrap());
    let delta = AgentLogKind::AgentMessageDelta {
        offset: 0,
        content: "part".into(),
    };
    let completed = AgentLogKind::TurnCompleted { turn_sequence: 1 };
    for (kind, carried) in [(message(), false), (delta, false), (completed, true)] {
        let run = run(&server, Proof::Complete, &kind).await;
        assert!(matches!(run.ended, Ok(Appended::Stored(_))), "{kind:?}");
        let commands = run.commands.lock().unwrap();
        let update = commands
            .iter()
            .find(|command| command.contains_key("update"))
            .unwrap();
        let change = update.get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        let fields = change.get_document("u").unwrap();
        let fields = fields.get_document("$set").unwrap();
        let expected = carried.then(|| stored.clone());
        assert_eq!(read(fields).unwrap(), expected, "{kind:?}");
    }
}

#[tokio::test]
async fn the_caller_ends_the_transaction_of_one_entry() {
    let server = Server::new();
    let (store, commands) = server.start().await;
    let audit = Audit {
        store: &store,
        created: &server.created,
        proof: Proof::Complete,
    };
    let mut session = store.client().start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let id = &server.agent.id;
    let kind = message();
    let written = append_in_transaction(&store, &audit, &mut session, id, TIME, &kind, enqueue);
    assert!(matches!(written.await, Ok(entry) if entry.seq == 2));
    assert_eq!(trace(&commands), WRITTEN);
    session.abort_transaction().await.unwrap();
}
