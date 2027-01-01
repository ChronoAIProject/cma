//! What the application reads for the ownership closure of an archive.
use super::*;
use crate::store::agent_log_segments::source_keys::CmaReadPort;
#[cfg(test)]
use cma_core_store::retirement_archive::selection::{self, Closure};
use cma_core_store::{
    agent_log_storage::scan_telemetry::Counters,
    retirement_archive::selection::{ArchivePort, ShapeChecks},
};
use std::sync::Arc;

#[cfg(test)]
pub(super) fn validate_catalog() -> Result<()> {
    super::schema::catalog().validate()
}

#[cfg(test)]
pub(super) async fn selection(
    db: &Database,
    name: &str,
    closure: &Closure,
    session: &mut ClientSession,
) -> Result<Document> {
    let policy = super::schema::catalog().policy(name)?;
    selection::selection(db, name, policy, closure, &shapes(), session).await
}

pub(super) fn shapes() -> ShapeChecks {
    ShapeChecks {
        unknown_sandbox: crate::store::schema::unknown_version_filter(
            crate::store::sandbox_mongo::SANDBOXES,
        ),
        known_deletion: |row| {
            crate::document_artifacts::deletion::decode_audit(row)
                .map(|deletion| deletion.is_some())
                .map_err(|_| REFUSED)
        },
    }
}

#[cfg(test)]
pub(super) async fn identities(
    db: &Database,
    sandbox: &str,
    session: &mut ClientSession,
) -> Result<Closure> {
    selection::identities(
        db,
        sandbox,
        session,
        &ArchiveRows,
        crate::store::agent_provenance::read,
    )
    .await
}

pub(super) struct ArchiveRows;

impl ArchivePort for ArchiveRows {
    type Reads = CmaReadPort;

    fn read_sandbox(&self, row: &Document) -> Result<Sandbox> {
        read_sandbox(row).map_err(|_| REFUSED)
    }

    fn require_accepted(&self, row: &Document, request: &Request, bytes: &[u8]) -> Result<()> {
        accepted(row, request, bytes).map(|_| ())
    }

    fn scan_counters(&self) -> Arc<Counters> {
        crate::store::agent_log_telemetry::counters()
    }
}
