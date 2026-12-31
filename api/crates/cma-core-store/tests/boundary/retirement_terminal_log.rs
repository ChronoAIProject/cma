use std::future::Future;
use std::sync::Mutex;

use cma_core_store::agent_log_codec::log_document;
use cma_core_store::agent_log_segments::{capture_legacy::LegacyScan, TransactionLogError};
use cma_core_store::agent_log_storage::{
    complete_scan::CompleteLogAudit, metadata::hash_raw, parse_integrity, scan::CompleteScan,
    scan_options::ScanOptions, semantic_audit::SemanticAuditTerminal, summary::LogSummary,
};
use cma_core_store::sandbox_storage::retirement_terminal_log::rules::{
    retired_row_fence, terminal_history, TerminalHistory,
};
use cma_core_store::sandbox_storage::retirement_terminal_log::{
    preempt_retired_row, prepare_legacy_terminal_log, publish_legacy_agent_retirement,
    terminal_agent_fields, LegacyAgentEnd,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_kit_mongo::guarded::PreemptionOutcome;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind, AgentStatus,
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    Client, ClientSession, Collection,
};

use super::agent_log_legacy_proof::{agent_at, checkpoint, FixtureReads};
use super::scripted_server::{found, matched, server, Commands};

/// What the application knows about the stored proof.
enum Proof {
    Trusted,
    WithoutCheckpoint,
    Unproved,
    Lost,
}

/// The log audit of an application, bound to the scripted server.
struct Audit {
    agents: Collection<Document>,
    log: Collection<Document>,
    proof: Proof,
    calls: Mutex<Vec<&'static str>>,
}

impl Audit {
    fn new(client: &Client, proof: Proof) -> Self {
        let database = client.database("retirement_terminal_log_fixture");
        Self {
            agents: database.collection("agents"),
            log: database.collection("agent_log"),
            proof,
            calls: Mutex::default(),
        }
    }

    fn call(&self, name: &'static str) {
        self.calls.lock().unwrap().push(name);
    }

    fn calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

impl SemanticAuditTerminal for Audit {
    fn abort<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        self.call("abort");
        Box::pin(async {})
    }
    fn quarantine<'a>(&'a self, _: &'a Document) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        self.call("quarantine");
        Box::pin(async { Ok(()) })
    }
}

struct Rows;

impl LegacyScan for Rows {
    fn observe<'a, F>(&'a mut self, future: F, _: bool) -> BoxFuture<'a, F::Output>
    where
        F: Future + Send + 'a,
    {
        Box::pin(future)
    }
    fn document(&mut self, _: usize) {}
    fn complete(&mut self) {}
}

impl CompleteScan for Rows {
    async fn checkpoint(&mut self) {}
}

impl CompleteLogAudit for Audit {
    type Observation = Rows;

    fn agents(&self) -> &Collection<Document> {
        &self.agents
    }
    fn source(&self) -> &Collection<Document> {
        &self.log
    }
    fn scan_options(&self, snapshot: bool) -> ScanOptions {
        assert!(!snapshot, "the retirement reads in its own transaction");
        ScanOptions::new(snapshot, false)
    }
    fn batch_size(&self) -> Option<u32> {
        None
    }
    fn begin_scan(&self) -> Rows {
        self.call("scan");
        Rows
    }
    fn hash_head(&self) -> fn(&[u8]) -> [u8; 32] {
        hash_raw
    }
    fn validate_summary<'a>(
        &'a self,
        _: &'a Agent,
        _: &'a Document,
        _: &'a mut ClientSession,
        _: bool,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        self.call("validate");
        Box::pin(async { Ok(()) })
    }
    fn trusted_summary<'a>(
        &'a self,
        agent: &'a Agent,
        _: &'a Document,
        _: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<LogSummary>, TransactionLogError>> {
        self.call("trusted");
        let summary = LogSummary {
            entry_count: 1,
            encoded_bytes: 100,
            head_hash: [7; 32],
            semantic: None,
        };
        let proved = summary.with_semantic(checkpoint(agent, 1, true));
        Box::pin(async move {
            match self.proof {
                Proof::Trusted => Ok(Some(proved)),
                Proof::WithoutCheckpoint => Ok(Some(LogSummary {
                    semantic: None,
                    ..proved
                })),
                Proof::Unproved => Ok(None),
                Proof::Lost => Err(TransactionLogError::Driver(mongodb::error::Error::custom(
                    "lost",
                ))),
            }
        })
    }
}

fn created(agent: &Agent) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 1,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    }
}

/// An Agent with one row, the same Agent at its end, and its last row.
fn ending() -> (Agent, Agent, [AgentLogEntry; 1]) {
    let current = agent_at(1);
    let mut next = agent_at(2);
    next.revision += 1;
    next.status = AgentStatus::Deleted;
    let last = AgentLogEntry {
        seq: 2,
        kind: AgentLogKind::Deleted,
        ..created(&current)
    };
    (current, next, [last])
}

fn legacy_row() -> Document {
    doc! { "document_schema_version": 1_i64 }
}

fn lease() -> Document {
    doc! { "op_id": "fixture-retirement" }
}

/// Answer the Agent row with fence 4, this log, and an update that matches this many rows.
async fn answers(log: Vec<Document>, updated: i32) -> (Client, Commands) {
    server(move |name, command| match name {
        "find" if command.get_str("find").unwrap() == "agents" => found([doc! {
            "_id": "agt_fixture", "status": "ready", "op_lease": { "op_fence": 4_i64 },
            "document_schema_version": 1_i64, "last": 1_i64,
        }]),
        "find" => found(log.clone()),
        "update" => matched(updated),
        "insert" => doc! { "ok": 1, "n": 1 },
        _ => doc! { "ok": 1 },
    })
    .await
}

/// The name and the collection of every read and write.
fn traffic(commands: &Commands) -> Vec<String> {
    let commands = commands.lock().unwrap();
    let steps = commands.iter().filter_map(|command| {
        let (name, collection) = command.iter().next().unwrap();
        ["find", "update", "insert"]
            .contains(&name.as_str())
            .then(|| format!("{name} {}", collection.as_str().unwrap()))
    });
    steps.collect()
}

fn corrupt<T>(result: Result<T, ApplyError>) -> String {
    match result {
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(detail))) => detail,
        Err(error) => panic!("expected corrupt data, got {error:?}"),
        Ok(_) => panic!("expected corrupt data"),
    }
}

#[test]
fn only_an_unproved_log_is_read_in_full() {
    assert_eq!(
        terminal_history(Some((7, Some(3)))),
        TerminalHistory::Trusted(7, 3)
    );
    assert_eq!(
        terminal_history(Some((7, None::<u8>))),
        TerminalHistory::WithoutCheckpoint
    );
    assert_eq!(
        terminal_history(None::<(u8, Option<u8>)>),
        TerminalHistory::Unproved
    );
}

#[test]
fn only_the_next_fence_closes_a_row() {
    for (outcome, fence) in [
        (PreemptionOutcome::Applied { fence: 5 }, Ok(5)),
        (PreemptionOutcome::StaleFence, Err("conflict")),
        (PreemptionOutcome::Superseded, Err("conflict")),
    ] {
        assert_eq!(retired_row_fence(outcome, "conflict"), fence);
    }
}

#[tokio::test]
async fn a_trusted_log_closes_its_agent_and_appends_its_last_rows() {
    let (client, commands) = answers(vec![], 1).await;
    let mut session = client.start_session().await.unwrap();
    let audit = Audit::new(&client, Proof::Trusted);
    let (current, next, logs) = ending();
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let row = legacy_row();
    let written =
        publish_legacy_agent_retirement::<FixtureReads>(&audit, &mut session, &row, end, &lease())
            .await
            .unwrap();
    assert_eq!(written, (5, 2));
    assert_eq!(audit.calls(), ["trusted"], "the log is not read again");
    assert_eq!(
        traffic(&commands),
        ["find agents", "update agents", "insert agent_log"]
    );

    let commands = commands.lock().unwrap();
    let sent = |name| {
        commands
            .iter()
            .find(|sent| sent.contains_key(name))
            .unwrap()
    };
    let update = sent("update").get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let filter = update.get_document("q").unwrap();
    assert_eq!(filter.get_str("_id").unwrap(), "agt_fixture");
    assert_eq!(filter.get_i64("op_lease.op_fence").unwrap(), 4);
    let fields = update.get_document("u").unwrap();
    let fields = fields.get_document("$set").unwrap();
    assert_eq!(fields.get_str("status").unwrap(), "deleted");
    assert_eq!(fields.get_i64("last_seq").unwrap(), 2);
    let taken = doc! { "op_id": "fixture-retirement", "op_fence": 5_i64 };
    assert_eq!(fields.get_document("op_lease").unwrap(), &taken);
    let proof = parse_integrity(fields).unwrap().unwrap();
    assert_eq!((proof.head_seq, proof.entry_count), (2, 2));
    assert_eq!(proof.bound_agent_revision, next.revision);
    let last = RawDocumentBuf::try_from(&log_document(&logs[0]).unwrap()).unwrap();
    assert_eq!(proof.encoded_bytes, 100 + last.as_bytes().len());
    assert_eq!(proof.head_hash, hash_raw(last.as_bytes()));

    let insert = sent("insert");
    assert!(insert.get_bool("ordered").unwrap());
    let stored = insert.get_array("documents").unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        stored[0].as_document(),
        Some(&log_document(&logs[0]).unwrap())
    );
}

/// The audit reads the stored Agent once more only for a history that it cannot fold.
#[tokio::test]
async fn an_unproved_log_is_read_and_audited_before_its_end() {
    for (generation, valid) in [(None, true), (Some(4), false)] {
        let (mut current, mut next, logs) = ending();
        current.conversation.runtime_generation = generation;
        next.conversation.runtime_generation = generation;
        let first = log_document(&created(&current)).unwrap();
        let (client, commands) = answers(vec![first.clone()], 1).await;
        let mut session = client.start_session().await.unwrap();
        let audit = Audit::new(&client, Proof::Unproved);
        let end = LegacyAgentEnd {
            current: &current,
            next: &next,
            logs: &logs,
        };
        let row = legacy_row();
        let prepared = prepare_legacy_terminal_log::<FixtureReads>(&audit, &mut session, &row, end)
            .await
            .unwrap();
        assert_eq!(audit.calls(), ["trusted", "validate", "scan"]);
        let reads = ["find agents", "find agent_log", "find agents"];
        assert_eq!(traffic(&commands), reads[..if valid { 2 } else { 3 }]);

        let bytes = |row: &Document| RawDocumentBuf::try_from(row).unwrap().as_bytes().len();
        let last = log_document(&logs[0]).unwrap();
        let fields = terminal_agent_fields(&next, prepared.integrity).unwrap();
        let proof = parse_integrity(&fields).unwrap().unwrap();
        assert_eq!((proof.head_seq, proof.entry_count), (2, 2));
        assert_eq!(proof.encoded_bytes, bytes(&first) + bytes(&last));
        assert_eq!(
            (proof.semantic.through_seq, proof.semantic.valid),
            (2, valid)
        );
        assert_eq!(prepared.documents.len(), 1);
    }
}

#[tokio::test]
async fn a_damaged_log_is_quarantined_and_its_agent_stays() {
    let (current, next, logs) = ending();
    let gap = log_document(&logs[0]).unwrap();
    let (client, commands) = answers(vec![gap], 1).await;
    let mut session = client.start_session().await.unwrap();
    let audit = Audit::new(&client, Proof::Unproved);
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let row = legacy_row();
    let refused =
        publish_legacy_agent_retirement::<FixtureReads>(&audit, &mut session, &row, end, &lease())
            .await;
    assert!(matches!(refused, Err(ApplyError::Domain(_))), "{refused:?}");
    assert_eq!(
        audit.calls(),
        ["trusted", "validate", "scan", "abort", "quarantine"]
    );
    assert_eq!(traffic(&commands), ["find agents", "find agent_log"]);
}

/// None of these logs may reach a write.
#[tokio::test]
async fn a_failed_log_read_keeps_its_own_error() {
    let (client, commands) = answers(vec![], 1).await;
    let mut session = client.start_session().await.unwrap();
    let (current, next, logs) = ending();
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let row = legacy_row();
    let lost = Audit::new(&client, Proof::Lost);
    let failed = prepare_legacy_terminal_log::<FixtureReads>(&lost, &mut session, &row, end).await;
    assert!(matches!(failed, Err(ApplyError::Driver(_))));

    let bare = Audit::new(&client, Proof::WithoutCheckpoint);
    let refused = prepare_legacy_terminal_log::<FixtureReads>(&bare, &mut session, &row, end).await;
    assert_eq!(corrupt(refused), "terminal log has no semantic checkpoint");
    assert_eq!(bare.calls(), ["trusted"]);
    assert!(traffic(&commands).is_empty());
}

#[tokio::test]
async fn a_segmented_row_never_gets_a_legacy_end() {
    let (client, commands) = answers(vec![], 1).await;
    let mut session = client.start_session().await.unwrap();
    let audit = Audit::new(&client, Proof::Trusted);
    let (current, next, logs) = ending();
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let row = doc! {
        "document_schema_version": 2_i64, "agent_log_format": "segmented_v1",
        "agent_log_incarnation": "a".repeat(64), "agent_log_head_revision": 1_i64,
    };
    let refused =
        prepare_legacy_terminal_log::<FixtureReads>(&audit, &mut session, &row, end).await;
    assert_eq!(
        corrupt(refused),
        "retirement requires the segmented terminal writer"
    );
    assert!(audit.calls().is_empty());
    assert!(traffic(&commands).is_empty());
}

#[tokio::test]
async fn a_lost_fence_appends_nothing() {
    let (client, commands) = answers(vec![], 0).await;
    let mut session = client.start_session().await.unwrap();
    let audit = Audit::new(&client, Proof::Trusted);
    let (current, next, logs) = ending();
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let row = legacy_row();
    let refused =
        publish_legacy_agent_retirement::<FixtureReads>(&audit, &mut session, &row, end, &lease())
            .await;
    assert!(matches!(
        refused,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    let steps = traffic(&commands);
    assert!(steps.contains(&"update agents".into()) && !steps.contains(&"insert agent_log".into()));

    // A change that names the lease itself never reaches the server.
    let sent = traffic(&commands).len();
    let change = doc! { "$set": { "op_lease": {} } };
    let id = current.id.as_str();
    let invalid = preempt_retired_row(&audit.agents, &mut session, id, &lease(), change).await;
    corrupt(invalid);
    assert_eq!(traffic(&commands).len(), sent);
}

#[test]
fn a_position_beyond_bson_is_corrupt() {
    let (_, mut next, _) = ending();
    next.conversation.last_seq = i64::MAX as u64 + 1;
    let refused = terminal_agent_fields(&next, Document::new());
    assert_eq!(
        corrupt(refused),
        "agent log sequence exceeds the BSON integer range"
    );
}

/// The application runs this write inside boxed futures that move between threads.
#[tokio::test]
async fn the_write_may_move_between_threads() {
    let (client, _) = answers(vec![], 1).await;
    let mut session = client.start_session().await.unwrap();
    let audit = Audit::new(&client, Proof::Trusted);
    let (current, next, logs) = ending();
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let (row, lease) = (legacy_row(), lease());
    let write: BoxFuture<'_, _> = Box::pin(publish_legacy_agent_retirement::<FixtureReads>(
        &audit,
        &mut session,
        &row,
        end,
        &lease,
    ));
    assert!(write.await.is_ok());
}
