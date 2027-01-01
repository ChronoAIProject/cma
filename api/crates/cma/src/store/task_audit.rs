//! Application adapters for the Core Store task audit.
use super::sandbox_mongo::MongoSandboxStore;
use crate::config::task_audit::Selection;
#[cfg(test)]
use cma_core_store::task_audit::{
    self as timing,
    cohort_rules::{INDEX, MAX_ROWS},
    Entry, Phase, SampleTiming,
};
pub(in crate::store) use cma_core_store::task_audit::{measure_evidence_read, EvidenceRead};
use cma_core_store::task_audit::{AuditSnapshotPort, Report, StoredEvidence};
#[cfg(test)]
use mongodb::{bson::doc, options::ReadConcern, ClientSession};
use mongodb::{bson::Binary, Database};
#[cfg(test)]
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod cli;
#[cfg(test)]
mod tests;
pub(crate) use cli::command;
type Result<T> = std::result::Result<T, &'static str>;

/// The index that the migrations of this application build.
struct CommandCohort;

impl AuditSnapshotPort for CommandCohort {
    async fn command_cohort_identity(&self, database: &Database) -> Result<Binary> {
        super::migrations::require_command_cohort_index(database).await
    }
}

pub(in crate::store) async fn observe(
    store: &MongoSandboxStore,
    selection: &Selection,
) -> Result<Report> {
    store
        .core()
        .observe_task_audit(&StoredEvidence(store.logs()), &CommandCohort, selection)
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
            &StoredEvidence(store.logs()),
            &CommandCohort,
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
            &StoredEvidence(store.logs()),
            selection,
            bounds,
            observed,
            session,
            timing,
        )
        .await
}
