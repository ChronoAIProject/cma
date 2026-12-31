//! What the application reads for the ownership closure of an archive.
use super::*;
#[cfg(test)]
use cma_core_store::retirement_archive::selection::{self, Closure};
use cma_core_store::retirement_archive::selection::{
    require_own_creation, ArchivePort, ResourceKind, ShapeChecks, StoredResource,
};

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
    fn read_sandbox(&self, row: &Document) -> Result<Sandbox> {
        read_sandbox(row).map_err(|_| REFUSED)
    }

    fn require_accepted(&self, row: &Document, request: &Request, bytes: &[u8]) -> Result<()> {
        accepted(row, request, bytes).map(|_| ())
    }

    async fn read_resource(
        &self,
        db: &Database,
        kind: ResourceKind,
        row: &Document,
        session: &mut ClientSession,
    ) -> Result<StoredResource> {
        match kind {
            ResourceKind::Workspace => {
                let value = super::super::workspaces::read_workspace(row).map_err(|_| REFUSED)?;
                Ok(StoredResource {
                    sandbox: value.sandbox_id.to_string(),
                    workspace: None,
                    worktree: None,
                    agent: None,
                })
            }
            ResourceKind::Worktree => {
                let value = super::super::worktrees::read_worktree(row).map_err(|_| REFUSED)?;
                Ok(StoredResource {
                    sandbox: value.sandbox_id.to_string(),
                    workspace: Some(value.workspace_id.to_string()),
                    worktree: None,
                    agent: None,
                })
            }
            ResourceKind::Agent => read_agent_with_log(db, row, session).await,
        }
    }
}

async fn read_agent_with_log(
    db: &Database,
    row: &Document,
    session: &mut ClientSession,
) -> Result<StoredResource> {
    let value = super::super::agents::read_agent(row).map_err(|_| REFUSED)?;
    if row.contains_key(super::super::agent_log_integrity::QUARANTINE_FIELD) {
        return Err(REFUSED);
    }
    super::super::agent_log_integrity::scan_collection(
        super::super::agent_log_telemetry::ScanCaller::RecoveryProof,
        &db.collection::<Document>("agent_log"),
        &value.id,
        value.conversation.last_seq,
        session,
        crate::store::agent_log_integrity::ScanOptions::new(true, Default::default()),
        |entry| require_own_creation(entry, &value),
    )
    .await
    .map_err(|_| REFUSED)?;
    Ok(StoredResource {
        sandbox: value.sandbox_id.to_string(),
        workspace: Some(value.workspace_id.to_string()),
        worktree: Some(value.worktree_id.to_string()),
        agent: Some(value.id.to_string()),
    })
}
