//! Read back a previously accepted Workspace preparation recovery.

use super::{sandbox_mongo::MongoSandboxStore, workspaces::read_workspace};
use layer2_core::sandbox::{store::SandboxStoreError, Workspace};
use layer2_core::{Caller, WorkspaceId};
use mongodb::{bson::doc, options::ReadConcern};

pub(super) async fn replay(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
    caller: &Caller,
    operation_id: &str,
) -> Result<Workspace, SandboxStoreError> {
    let document = store
        .workspaces
        .find_one(doc! {"_id": id.as_str()})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::NotFound)?;
    let workspace = read_workspace(&document)?;
    workspace
        .prepare_recovery_replay(caller, operation_id)?
        .ok_or(SandboxStoreError::WorkspaceRecoveryConflict)?;
    Ok(workspace)
}
