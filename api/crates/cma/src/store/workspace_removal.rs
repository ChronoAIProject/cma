//! Bind guarded directory tombstone storage to the current Workspace transaction.

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus, Workspace};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

use super::sandbox_mongo::{signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::sandboxes::read_sandbox;
use super::workspace_admission::commit::RemovalChildren;
use super::workspace_admission::ApplyError;
use cma_core_store::workspace_directory_tombstones::{self, PENDING_DIR_TOMBSTONES};
pub(super) use workspace_directory_tombstones::{DirTombstone, IncarnationPath, TombstoneParent};

mod admission;
pub(in crate::store) use admission::{apply_removal, prepare_removal, PreparedWorkspaceRemoval};

pub(super) fn removal_tombstones(
    workspace: &Workspace,
    children: &RemovalChildren,
) -> Result<Vec<IncarnationPath>, ApplyError> {
    workspace_directory_tombstones::removal_tombstones(
        workspace,
        &children.agents,
        children.worktrees.values(),
    )
}

impl MongoSandboxStore {
    /// Record paths taken from victims whose exact lineage the caller fenced.
    /// The caller commits these together with local deletion and its obligations.
    pub(super) async fn append_dir_tombstones(
        &self,
        tx: &mut ClientSession,
        parent: &TombstoneParent<'_>,
        incarnation_paths: &[IncarnationPath],
    ) -> Result<(), ApplyError> {
        let (_, home_identity) = self.read_tombstone_parent(tx, parent).await?;
        let Some(mutation) = workspace_directory_tombstones::append_dir_tombstones(
            &home_identity,
            incarnation_paths,
        )?
        else {
            return Ok(());
        };
        self.update_dir_tombstones(tx, parent, mutation).await
    }

    /// Read only entries bound to the retained home of this operation.
    pub(super) async fn read_dir_tombstones(
        &self,
        tx: &mut ClientSession,
        parent: &TombstoneParent<'_>,
    ) -> Result<Vec<DirTombstone>, ApplyError> {
        let (row, home_identity) = self.read_tombstone_parent(tx, parent).await?;
        workspace_directory_tombstones::parse_dir_tombstones(
            row.get(PENDING_DIR_TOMBSTONES),
            &home_identity,
        )
    }

    /// The caller supplies exact tombstones confirmed by the fenced runtime
    /// receipt for the same retained home.
    pub(super) async fn clear_dir_tombstones(
        &self,
        tx: &mut ClientSession,
        parent: &TombstoneParent<'_>,
        confirmed: &[DirTombstone],
    ) -> Result<(), ApplyError> {
        let (_, home_identity) = self.read_tombstone_parent(tx, parent).await?;
        let Some(mutation) =
            workspace_directory_tombstones::clear_dir_tombstones(&home_identity, confirmed)?
        else {
            return Ok(());
        };
        self.update_dir_tombstones(tx, parent, mutation).await
    }

    async fn read_tombstone_parent(
        &self,
        tx: &mut ClientSession,
        expected: &TombstoneParent<'_>,
    ) -> Result<(Document, String), ApplyError> {
        let id = expected.sandbox.id.as_str();
        if check_fence(&self.sandboxes, tx, id, expected.op_fence)
            .await
            .map_err(tombstone_guard_error)?
            != FenceCheck::Current
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        workspace_directory_tombstones::read_tombstone_parent(
            &self.sandboxes,
            tx,
            expected,
            read_sandbox,
        )
        .await
    }

    async fn update_dir_tombstones(
        &self,
        tx: &mut ClientSession,
        parent: &TombstoneParent<'_>,
        mutation: Document,
    ) -> Result<(), ApplyError> {
        // The preceding read establishes exact lineage and home in the same
        // snapshot. A concurrent change to either invalidates this write.
        let status = mongodb::bson::serialize_to_bson(&parent.sandbox.status)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        let status = status.as_str().ok_or_else(|| {
            ApplyError::Domain(SandboxStoreError::Corrupt(
                "parent status is not a string".into(),
            ))
        })?;
        match transition_with_fence(
            &self.sandboxes,
            tx,
            parent.sandbox.id.as_str(),
            parent.op_fence,
            status,
            mutation,
        )
        .await
        .map_err(tombstone_guard_error)?
        {
            TransitionOutcome::Applied => Ok(()),
            TransitionOutcome::StaleFence | TransitionOutcome::Superseded => {
                Err(ApplyError::Domain(SandboxStoreError::Conflict))
            }
        }
    }
}

fn tombstone_guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(message))
        }
    }
}
