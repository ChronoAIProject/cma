//! Application adapters for the Core Store task audit.
use super::sandbox_mongo::MongoSandboxStore;
use crate::config::task_audit::Selection;
use crate::store::transaction_terminal::GuardedTerminal as _;
#[cfg(test)]
use cma_core_store::task_audit::{
    self as timing,
    cohort_rules::{INDEX, MAX_ROWS},
    Entry, Phase, SampleTiming,
};
pub(in crate::store) use cma_core_store::task_audit::{measure_evidence_read, EvidenceRead};
use cma_core_store::task_audit::{AuditSnapshotPort, Report};
#[cfg(test)]
use mongodb::{bson::doc, options::ReadConcern};
use mongodb::{bson::Binary, ClientSession, Database};
#[cfg(test)]
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod cli;
mod evidence;
#[cfg(test)]
mod tests;
pub(crate) use cli::command;
type Result<T> = std::result::Result<T, &'static str>;

impl AuditSnapshotPort for evidence::Port<'_> {
    async fn command_cohort_identity(&self, database: &Database) -> Result<Binary> {
        super::migrations::require_command_cohort_index(database).await
    }

    async fn abort_snapshot(&self, session: &mut ClientSession) -> mongodb::error::Result<()> {
        session.abort_guarded().await
    }
}

pub(in crate::store) async fn observe(
    store: &MongoSandboxStore,
    selection: &Selection,
) -> Result<Report> {
    store
        .core()
        .observe_task_audit(&evidence::Port(store), selection)
        .await
}

#[cfg(test)]
async fn observe_snapshot(
    store: &MongoSandboxStore,
    selection: &Selection,
    observed: u64,
    identity: &Binary,
    timing: &mut SampleTiming,
) -> Result<Report> {
    store
        .core()
        .observe_audit_snapshot(
            &evidence::Port(store),
            selection,
            observed,
            identity,
            timing,
        )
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

#[cfg(test)]
async fn read(
    store: &MongoSandboxStore,
    selection: &Selection,
    bounds: (u64, u64),
    observed: u64,
    session: &mut ClientSession,
    timing: &mut SampleTiming,
) -> Result<Report> {
    store
        .core()
        .read_task_audit(
            &evidence::Port(store),
            selection,
            bounds,
            observed,
            session,
            timing,
        )
        .await
}
