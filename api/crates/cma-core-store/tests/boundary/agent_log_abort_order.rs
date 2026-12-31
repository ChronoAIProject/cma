//! A guarded step that fails after its start aborts the transaction it has started. Nothing is
//! committed then, and the caller keeps the progress that it had before.

use super::{
    agent_log_audit_unit::stored,
    agent_log_legacy_proof::{agent_at, row, steps, FixtureReads, LentStore},
    played_server::{self, page, refused, uncertain, Server},
};
use cma_core_store::{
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
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::doc, Database};

const AGENT: &str = "agt_fixture";
const UNCHANGED: EnvelopeFilter = |agent, _| Ok(doc! { "_id": agent.id.as_str() });
const BARRIER: &str = "aggregate in";
const ABORT: &str = "abortTransaction in";
const COMMIT: &str = "commitTransaction in";
const PROGRESS: &str = "update agent_log_audits in";

fn database(store: &LentStore) -> Database {
    store.client.database(played_server::DATABASE)
}

/// The stored audit with a lease that is still live.
fn live() -> Progress {
    let mut progress = progress::read(stored(), AGENT, "audit").unwrap();
    progress.expires_at_ms = i64::MAX;
    progress
}

/// The commands of one step. A driver may send the same commit again.
fn once(server: &Server) -> Vec<String> {
    let mut sent = steps(server);
    sent.dedup();
    sent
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
        server
            .lock()
            .unwrap()
            .find("agents", page(vec![row(0, None)]));
        let advanced = advance(store.logs(), &agent_at(0), UNCHANGED).await;
        assert!(advanced.is_err());
        let sent = steps(&server);
        assert_eq!(sent.first().unwrap(), BARRIER);
        assert_eq!(sent[sent.len() - 2..], ["update agents in", ABORT]);
        assert!(!sent.contains(&COMMIT.to_owned()));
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
        server
            .lock()
            .unwrap()
            .find("agents", page(vec![row(0, None)]));
        let advanced = advance(store.logs(), &agent_at(0), UNCHANGED).await;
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
        let sent = once(&server);
        assert_eq!(sent[sent.len() - 2..], ["update agents in", COMMIT]);
        server.lock().unwrap().commits.clear();
    }
}
