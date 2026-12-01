//! Read the exact Workspace and its active roots under one read-only snapshot.
use std::time::Duration;

use layer2_core::sandbox::workspace_archive::{
    ArchiveSourceSnapshot, WorkspaceArchiveReadStore, MAX_ARCHIVE_WORKTREES,
};
use layer2_core::{sandbox::SandboxStoreError, WorkspaceId};
use mongodb::bson::doc;

use super::{
    sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox, snapshot_collection::collection,
    workspaces::read_workspace, worktrees::read_worktree,
};

const READ_TIMEOUT: Duration = Duration::from_secs(10);

#[async_trait::async_trait]
impl WorkspaceArchiveReadStore for MongoSandboxStore {
    async fn read_source_snapshot(
        &self,
        workspace_id: &WorkspaceId,
    ) -> Result<Option<ArchiveSourceSnapshot>, SandboxStoreError> {
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let Some(workspace) = collection(&self.workspaces, true)
            .find_one(doc! { "_id": workspace_id.as_str() })
            .max_time(READ_TIMEOUT)
            .session(&mut session)
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let workspace = read_workspace(&workspace)?;
        let sandbox = collection(&self.sandboxes, true)
            .find_one(doc! { "_id": workspace.sandbox_id.as_str() })
            .max_time(READ_TIMEOUT)
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or_else(|| SandboxStoreError::Corrupt("Workspace parent is missing".into()))?;
        let sandbox = read_sandbox(&sandbox)?;
        let mut cursor = collection(&self.worktrees, true)
            .find(doc! {
                "workspace_id": workspace_id.as_str(),
                // Retained tombstones are outside the root roster. Both copies
                // must agree so a corrupt status reaches the record decoder.
                "$nor": [{ "status": "removed", "record.status": "removed" }],
            })
            .sort(doc! { "name": 1 })
            .limit(MAX_ARCHIVE_WORKTREES as i64 + 1)
            .max_time(READ_TIMEOUT)
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let mut worktrees = Vec::new();
        while cursor.advance(&mut session).await.map_err(unavailable)? {
            worktrees.push(read_worktree(
                &cursor.deserialize_current().map_err(unavailable)?,
            )?);
        }
        Ok(Some(ArchiveSourceSnapshot {
            sandbox,
            workspace,
            worktrees,
        }))
    }
}

fn unavailable(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("Workspace archive snapshot could not be read".into())
}
