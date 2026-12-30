//! Open the application's read-only snapshot for the Core Store task audit.
use super::sandbox_mongo::MongoSandboxStore;
use crate::config::task_audit::Selection;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::task_audit::{
    self as timing,
    cohort_rules::{audit_snapshot_abort, audit_snapshot_recheck, CollectionIdentity},
    Phase, Report, SampleTiming,
};
#[cfg(test)]
use cma_core_store::task_audit::{
    cohort_rules::{INDEX, MAX_ROWS},
    Entry,
};
pub(in crate::store) use cma_core_store::task_audit::{measure_evidence_read, EvidenceRead};
#[cfg(test)]
use mongodb::bson::doc;
use mongodb::{bson::Binary, options::ReadConcern, ClientSession, Database};
#[cfg(test)]
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

mod cli;
mod evidence;
#[cfg(test)]
mod tests;
pub(crate) use cli::command;
type Result<T> = std::result::Result<T, &'static str>;

pub(in crate::store) async fn observe(
    store: &MongoSandboxStore,
    selection: &Selection,
) -> Result<Report> {
    timing::sample(async |timing| {
        let observed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "invalid_selection")?
            .as_secs();
        let database = store.client.database(&store.agent_commands.namespace().db);
        let identity = super::migrations::require_command_cohort_index(&database)
            .await
            .map_err(|_| "database")?;
        observe_snapshot(store, selection, observed, &database, &identity, timing).await
    })
    .await
}

#[cfg(test)]
pub(in crate::store) async fn read_fixture_snapshot(
    store: &MongoSandboxStore,
    selection: &Selection,
    observed: u64,
    session: &mut ClientSession,
) -> Result<Report> {
    read(
        store,
        selection,
        selection.bounds(observed)?,
        observed,
        session,
        &mut SampleTiming::new(),
    )
    .await
}

// formal: blocked — The MongoDB driver supplies the session and both observed identities. | task_audit::cohort_rules::audit_snapshot_recheck | task_audit::cohort_rules::audit_snapshot_abort
async fn observe_snapshot(
    store: &MongoSandboxStore,
    selection: &Selection,
    observed: u64,
    database: &Database,
    identity: &Binary,
    timing: &mut SampleTiming,
) -> Result<Report> {
    timing.enter(Phase::SnapshotSetup);
    let (from, to) = selection.bounds(observed)?;
    let mut session = store.client.start_session().await.map_err(|_| "database")?;
    // Deliberately bypass ordinary work transaction setup: it can publish a
    // work-authority fence. This transaction reads and aborts, never commits.
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .await
        .map_err(|_| "database")?;
    let result = async {
        let report = read(store, selection, (from, to), observed, &mut session, timing).await?;
        // Recheck while the snapshot is open. A drop before its first read can
        // otherwise make the hinted count and find return a false healthy zero.
        timing.enter(Phase::IndexRecheck);
        let current = super::migrations::require_command_cohort_index(database)
            .await
            .map_err(|_| "database")?;
        audit_snapshot_recheck(
            report,
            CollectionIdentity {
                subtype: identity.subtype.into(),
                bytes: &identity.bytes,
            },
            CollectionIdentity {
                subtype: current.subtype.into(),
                bytes: &current.bytes,
            },
        )
    }
    .await;
    timing.enter(Phase::TransactionAbort);
    audit_snapshot_abort(result, session.abort_guarded().await)
}

async fn read(
    store: &MongoSandboxStore,
    selection: &Selection,
    (from, to): (u64, u64),
    observed: u64,
    session: &mut ClientSession,
    timing: &mut SampleTiming,
) -> Result<Report> {
    store
        .core()
        .read_task_audit(
            &evidence::Port(store),
            selection,
            (from, to),
            observed,
            session,
            timing,
        )
        .await
}
