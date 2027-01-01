use cma_core_store::agent_log_codec::log_document;
use cma_core_store::agent_log_storage::{
    metadata::hash_raw, parse_integrity, INTEGRITY_FIELD, QUARANTINE_FIELD,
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
    Client,
};

use super::agent_log_legacy_proof::{agent_at, integrity, LentStore};
use super::scripted_server::{found, matched, server, Commands};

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

/// The row of an Agent whose stored proof covers its one log row.
fn proved_row(agent: &Agent) -> Document {
    let first = RawDocumentBuf::try_from(&log_document(&created(agent)).unwrap()).unwrap();
    let mut proof = integrity(agent, 1, true);
    proof.encoded_bytes = 100;
    proof.head_hash = hash_raw(first.as_bytes());
    let mut row = legacy_row();
    row.insert(INTEGRITY_FIELD, proof.to_document().unwrap());
    row
}

fn lease() -> Document {
    doc! { "op_id": "fixture-retirement" }
}

/// Answer the Agent row with fence 4, this log, and an update that matches this many rows.
/// A read by ID gets the first row of the log. A read behind the first row gets nothing.
async fn answers(log: Vec<Document>, updated: i32) -> (LentStore, Commands) {
    let (client, commands) = server(move |name, command| match name {
        "find" if command.get_str("find").unwrap() == "agents" => found([doc! {
            "_id": "agt_fixture", "status": "ready", "op_lease": { "op_fence": 4_i64 },
            "document_schema_version": 1_i64, "last": 1_i64,
        }]),
        "find" => {
            let filter = command.get_document("filter").unwrap();
            if filter.contains_key("_id") {
                found(log.first().cloned())
            } else if filter.contains_key("seq") {
                found([])
            } else {
                found(log.clone())
            }
        }
        "update" => matched(updated),
        "insert" => doc! { "ok": 1, "n": 1 },
        _ => doc! { "ok": 1 },
    })
    .await;
    (lent(client), commands)
}

fn lent(client: Client) -> LentStore {
    LentStore::on(client, "retirement_terminal_log_fixture", true)
}

/// The name and the collection of every read and write, and each abort.
fn traffic(commands: &Commands) -> Vec<String> {
    let commands = commands.lock().unwrap();
    let steps = commands.iter().filter_map(|command| {
        let (name, collection) = command.iter().next().unwrap();
        match name.as_str() {
            "find" | "update" | "insert" => {
                Some(format!("{name} {}", collection.as_str().unwrap()))
            }
            "abortTransaction" => Some("abort".into()),
            _ => None,
        }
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
    let (current, next, logs) = ending();
    let first = log_document(&created(&current)).unwrap();
    let (store, commands) = answers(vec![first], 1).await;
    let mut session = store.session().await;
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let row = proved_row(&current);
    let written =
        publish_legacy_agent_retirement(store.logs(), &mut session, &row, end, &lease()).await;
    assert_eq!(written.unwrap(), (5, 2));
    let steps = [
        "find agent_log",
        "find agent_log",
        "find agents",
        "update agents",
        "insert agent_log",
    ];
    assert_eq!(traffic(&commands), steps);

    let commands = commands.lock().unwrap();
    let points = commands
        .iter()
        .filter(|sent| sent.get_str("find").is_ok_and(|name| name == "agent_log"));
    for point in points {
        let single = point.get_bool("singleBatch").unwrap();
        assert!(single, "the log is not read again");
    }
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
        let (store, commands) = answers(vec![first.clone()], 1).await;
        let mut session = store.session().await;
        let end = LegacyAgentEnd {
            current: &current,
            next: &next,
            logs: &logs,
        };
        let row = legacy_row();
        let prepared = prepare_legacy_terminal_log(store.logs(), &mut session, &row, end)
            .await
            .unwrap();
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

/// The transaction ends before the damage is recorded, and no row is appended.
#[tokio::test]
async fn a_damaged_log_is_quarantined_and_its_agent_stays() {
    let (current, next, logs) = ending();
    let gap = log_document(&logs[0]).unwrap();
    let (store, commands) = answers(vec![gap], 1).await;
    let mut session = store.session().await;
    session.start_transaction().await.unwrap();
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let row = legacy_row();
    let refused =
        publish_legacy_agent_retirement(store.logs(), &mut session, &row, end, &lease()).await;
    assert!(matches!(refused, Err(ApplyError::Domain(_))), "{refused:?}");
    let steps = ["find agents", "find agent_log", "abort", "update agents"];
    assert_eq!(traffic(&commands), steps);
    let commands = commands.lock().unwrap();
    let update = commands
        .iter()
        .find(|sent| sent.contains_key("update"))
        .unwrap();
    assert!(!update.contains_key("autocommit"));
    let change = update.get_array("updates").unwrap()[0].as_document();
    let fields = change.unwrap().get_document("u").unwrap();
    let fields = fields.get_document("$set").unwrap();
    assert!(fields.contains_key(QUARANTINE_FIELD) && !fields.contains_key("status"));
}

/// This log may not reach a write.
#[tokio::test]
async fn a_failed_log_read_keeps_its_own_error() {
    let (client, commands) = server(|_, _| doc! { "ok": 0, "code": 8000, "errmsg": "lost" }).await;
    let store = lent(client);
    let mut session = store.session().await;
    let (current, next, logs) = ending();
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let row = proved_row(&current);
    let failed = prepare_legacy_terminal_log(store.logs(), &mut session, &row, end).await;
    assert!(matches!(failed, Err(ApplyError::Driver(_))));
    assert_eq!(traffic(&commands), ["find agent_log"]);

    // The proof is damaged: the retirement keeps its own answer and quarantines nothing here.
    let mut damaged = row;
    let proof = damaged.get_document_mut(INTEGRITY_FIELD).unwrap();
    proof.insert("entry_count", 3_i64);
    let refused = prepare_legacy_terminal_log(store.logs(), &mut session, &damaged, end).await;
    assert!(matches!(
        refused,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert!(!traffic(&commands).contains(&"update agents".into()));
}

#[tokio::test]
async fn a_segmented_row_never_gets_a_legacy_end() {
    let (store, commands) = answers(vec![], 1).await;
    let mut session = store.session().await;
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
    let refused = prepare_legacy_terminal_log(store.logs(), &mut session, &row, end).await;
    assert_eq!(
        corrupt(refused),
        "retirement requires the segmented terminal writer"
    );
    assert!(traffic(&commands).is_empty());
}

#[tokio::test]
async fn a_lost_fence_appends_nothing() {
    let (current, next, logs) = ending();
    let first = log_document(&created(&current)).unwrap();
    let (store, commands) = answers(vec![first], 0).await;
    let mut session = store.session().await;
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let row = proved_row(&current);
    let refused =
        publish_legacy_agent_retirement(store.logs(), &mut session, &row, end, &lease()).await;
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
    let invalid = preempt_retired_row(&store.agents, &mut session, id, &lease(), change).await;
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
    let (current, next, logs) = ending();
    let first = log_document(&created(&current)).unwrap();
    let (store, _) = answers(vec![first], 1).await;
    let mut session = store.session().await;
    let end = LegacyAgentEnd {
        current: &current,
        next: &next,
        logs: &logs,
    };
    let (row, lease) = (proved_row(&current), lease());
    let write: BoxFuture<'_, _> = Box::pin(publish_legacy_agent_retirement(
        store.logs(),
        &mut session,
        &row,
        end,
        &lease,
    ));
    assert!(write.await.is_ok());
}
