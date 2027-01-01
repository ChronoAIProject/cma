//! A guarded step that fails after its start aborts the transaction it has started. Nothing is
//! committed then, and the caller keeps the progress that it had before.

use super::{
    agent_log_audit_unit::stored,
    agent_log_legacy_proof::{agent_at, row, steps, FixtureReads, LentStore},
    played_server::{self, page, refused, take, uncertain, Server},
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        active_proof::prepare_command,
        audit::{
            self,
            persistence::{self, Batch},
            progress, Progress,
        },
        TransactionLogError, AUDITS,
    },
    agent_log_storage::inactivity::{
        audit::{advance, EnvelopeFilter},
        Preparation,
    },
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind};
use mongodb::{
    bson::{doc, serialize_to_vec, DateTime},
    Database,
};

const AGENT: &str = "agt_fixture";
const UNCHANGED: EnvelopeFilter = |agent, _| Ok(doc! { "_id": agent.id.as_str() });
const BARRIER: &str = "aggregate in";
const ABORT: &str = "abortTransaction in";
/// An audit holds its lease for half a minute.
const LEASE_MS: i64 = 30_000;
const COMMIT: &str = "commitTransaction in";
const PROGRESS: &str = "update agent_log_audits in";
/// One step over a log of one row, up to its write.
const AUDITED: [&str; 6] = [
    BARRIER,
    "find agents in",
    "find agent_log in",
    "aggregate agent_log in",
    "find agent_log in",
    "update agents in",
];

fn database(store: &LentStore) -> Database {
    store.client.database(played_server::DATABASE)
}

/// The stored audit with a lease that is still live.
fn live() -> Progress {
    let mut row = stored();
    row.insert("expires_at_ms", i64::MAX);
    progress::read(row, AGENT, "audit").unwrap()
}

/// The commands of one step. A driver may send the same commit again.
fn once(server: &Server) -> Vec<String> {
    let mut sent = steps(server);
    sent.dedup();
    sent
}

/// An Agent with one stored log row. The server answers its tip, its size and the row.
fn logged(server: &Server) -> Agent {
    let agent = agent_at(1);
    let created = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 1,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    };
    let stored = log_document(&created).unwrap();
    let bytes = serialize_to_vec(&stored).unwrap().len() as i64;
    let tip = doc! {"seq": 1_i64, "document_schema_version": DOCUMENT_SCHEMA_VERSION};
    let mut measured = tip.clone();
    measured.insert("bytes", bytes);
    let mut legacy = row(1, None);
    legacy.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
    let mut script = server.lock().unwrap();
    script.find("agents", page(vec![legacy]));
    for answer in [tip, measured, stored] {
        script.find("agent_log", page(vec![answer]));
    }
    agent
}

#[tokio::test]
async fn a_failed_step_aborts_the_transaction_that_it_started() {
    let (store, server) = LentStore::played(true).await;
    let database = database(&store);
    let answers = |find: Option<&'static str>, updates: Vec<_>| {
        let mut script = server.lock().unwrap();
        script.finds.clear();
        if let Some(collection) = find {
            script.find(collection, refused());
        }
        script.updates = updates.into();
    };

    // A read that the server refuses comes before every write of these steps.
    answers(Some("agents"), vec![]);
    let advanced = advance(store.logs(), &agent_at(4), UNCHANGED).await;
    assert!(matches!(advanced, Err(TransactionLogError::Driver(_))));
    assert_eq!(steps(&server), [BARRIER, "find agents in", ABORT]);

    answers(Some("agents"), vec![]);
    let prepared = prepare_command::prepare::<FixtureReads>(&store.client, &database, AGENT).await;
    assert_eq!(
        prepared,
        Err("active log proof could not establish the original current head")
    );
    assert_eq!(steps(&server), [BARRIER, "find agents in", ABORT]);

    let read = format!("find {AUDITS} in");
    answers(Some(AUDITS), vec![]);
    let claimed =
        progress::claim::<FixtureReads>(&store.client, &database, AGENT, "audit", false).await;
    assert!(matches!(claimed, Err(SandboxStoreError::Unavailable(_))));
    assert_eq!(steps(&server), [BARRIER, read.as_str(), ABORT]);

    answers(Some(AUDITS), vec![]);
    let installed = audit::install::<FixtureReads>(&store.client, &database, AGENT, "audit").await;
    assert!(matches!(installed, Err(SandboxStoreError::Unavailable(_))));
    assert_eq!(steps(&server), [BARRIER, read.as_str(), ABORT]);

    // A refused write and a changed row end the same transaction.
    let changed = doc! {"ok": 1, "n": 0_i32, "nModified": 0_i32};
    for (answer, conflict) in [(refused(), false), (changed.clone(), true)] {
        answers(None, vec![answer.clone()]);
        let mut progress = live();
        let before = progress.document().unwrap();
        let written =
            persistence::write(&store.client, &database, &mut progress, &Batch::default()).await;
        assert_eq!(written == Err(SandboxStoreError::Conflict), conflict);
        assert!(written.is_err());
        assert_eq!(progress.document().unwrap(), before);
        assert_eq!(steps(&server), [BARRIER, PROGRESS, ABORT]);

        answers(None, vec![answer]);
        let advanced = advance(store.logs(), &logged(&server), UNCHANGED).await;
        assert!(match advanced {
            Err(TransactionLogError::Domain(error)) =>
                conflict && error == SandboxStoreError::Conflict,
            Err(TransactionLogError::Driver(_)) => !conflict,
            Ok(_) => false,
        });
        assert_eq!(steps(&server), [&AUDITED[..], &[ABORT]].concat());
    }
}

#[tokio::test]
async fn only_an_acknowledged_commit_reports_progress() {
    let (store, server) = LentStore::played(true).await;
    let database = database(&store);
    for answer in [None, Some(refused()), Some(uncertain())] {
        let committed = answer.is_none();
        let commits = |server: &Server| {
            server.lock().unwrap().commits = answer.iter().cloned().cycle().take(30).collect();
        };

        commits(&server);
        let mut progress = live();
        let before = progress.document().unwrap();
        let written =
            persistence::write(&store.client, &database, &mut progress, &Batch::default()).await;
        assert_eq!(written.is_ok(), committed);
        assert_eq!(progress.document().unwrap() != before, committed);
        assert_eq!(once(&server), [BARRIER, PROGRESS, COMMIT]);

        // The next caller resumes the same audit from its stored row.
        commits(&server);
        server.lock().unwrap().find(AUDITS, page(vec![stored()]));
        let claimed =
            progress::claim::<FixtureReads>(&store.client, &database, AGENT, "audit", false).await;
        assert_eq!(claimed.is_ok(), committed);
        assert!(committed || matches!(claimed, Err(SandboxStoreError::Unavailable(_))));
        let read = format!("find {AUDITS} in");
        assert_eq!(once(&server), [BARRIER, read.as_str(), PROGRESS, COMMIT]);

        // The certificate of a legacy log is a conflict unless its page is known to be stored.
        commits(&server);
        let advanced = advance(store.logs(), &logged(&server), UNCHANGED).await;
        match advanced {
            Ok(state) => assert!(committed && state == Preparation::Certified),
            Err(error) => assert!(
                !committed
                    && matches!(
                        error,
                        TransactionLogError::Domain(SandboxStoreError::Conflict)
                    )
            ),
        }
        assert_eq!(once(&server), [&AUDITED[..], &[COMMIT]].concat());
        server.lock().unwrap().commits.clear();
    }
}

/// The server compares the stored lease with the time of the writer. A lease that ends exactly then
/// is over, and the next lease counts from the same time.
#[tokio::test]
async fn a_lease_that_ends_at_the_time_of_the_write_matches_no_write() {
    let (store, server) = LentStore::played(true).await;
    let database = database(&store);
    let mut progress = live();
    let held = progress.document().unwrap();
    let before = DateTime::now().timestamp_millis();
    persistence::write(&store.client, &database, &mut progress, &Batch::default())
        .await
        .unwrap();
    let after = DateTime::now().timestamp_millis();

    let sent = take(&server);
    let update = sent.iter().find(|command| command.contains_key("update"));
    let update = update.unwrap().get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let at = progress
        .document()
        .unwrap()
        .get_i64("expires_at_ms")
        .unwrap()
        - LEASE_MS;
    assert!((before..=after).contains(&at));
    let mut filter = doc! { "format_version": 2_i64, "status": "running" };
    for name in ["_id", "holder", "fence", "step"] {
        filter.insert(name, held.get(name).unwrap().clone());
    }
    filter.insert("expires_at_ms", doc! { "$gt": at });
    let found = update.get_document("q").unwrap();
    assert_eq!(found.len(), filter.len());
    for (name, value) in &filter {
        assert_eq!(found.get(name), Some(value), "{name}");
    }
}
