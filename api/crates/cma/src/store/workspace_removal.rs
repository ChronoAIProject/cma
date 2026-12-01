//! Workspace removal admission under a Mongo transaction.

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus, Workspace};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

use super::sandbox_mongo::{signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::sandboxes::read_sandbox;
use super::workspace_admission::commit::RemovalChildren;
use super::workspace_admission::ApplyError;

mod admission;
pub(in crate::store) use admission::{apply_removal, prepare_removal, PreparedWorkspaceRemoval};

const PENDING_DIR_TOMBSTONES: &str = "pending_dir_tombstones";

/// The parent and current operation fence observed in the caller's transaction.
pub(super) struct TombstoneParent<'a> {
    pub sandbox: &'a Sandbox,
    pub op_fence: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct IncarnationPath {
    pub incarnation_id: String,
    pub path: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DirTombstone {
    pub home_identity: String,
    pub incarnation_id: String,
    pub path: String,
}

pub(super) fn removal_tombstones(
    workspace: &Workspace,
    children: &RemovalChildren,
) -> Result<Vec<IncarnationPath>, ApplyError> {
    Ok(workspace
        .removal_directory_paths(&children.agents, children.worktrees.values())
        .map_err(ApplyError::Domain)?
        .into_iter()
        .map(|(incarnation_id, path)| IncarnationPath {
            incarnation_id,
            path,
        })
        .collect())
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
        let mut paths = incarnation_paths.iter().collect::<Vec<_>>();
        paths.sort_unstable();
        paths.dedup();
        if paths.is_empty() {
            return Ok(());
        }
        let rows = paths
            .into_iter()
            .map(|path| {
                validate_incarnation_path(&path.incarnation_id, &path.path)?;
                tombstone_bson(&DirTombstone {
                    home_identity: home_identity.clone(),
                    incarnation_id: path.incarnation_id.clone(),
                    path: path.path.clone(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.update_dir_tombstones(
            tx,
            parent,
            doc! {"$addToSet": {PENDING_DIR_TOMBSTONES: {"$each": rows}}},
        )
        .await
    }

    /// Read only entries bound to the retained home of this operation.
    #[allow(dead_code, reason = "transaction contract for retained-home revive")]
    pub(super) async fn read_dir_tombstones(
        &self,
        tx: &mut ClientSession,
        parent: &TombstoneParent<'_>,
    ) -> Result<Vec<DirTombstone>, ApplyError> {
        let (row, home_identity) = self.read_tombstone_parent(tx, parent).await?;
        parse_dir_tombstones(row.get(PENDING_DIR_TOMBSTONES), &home_identity)
    }

    /// The caller supplies exact tombstones confirmed by the fenced runtime
    /// receipt for the same retained home.
    #[allow(dead_code, reason = "transaction contract for retained-home revive")]
    pub(super) async fn clear_dir_tombstones(
        &self,
        tx: &mut ClientSession,
        parent: &TombstoneParent<'_>,
        confirmed: &[DirTombstone],
    ) -> Result<(), ApplyError> {
        let (_, home_identity) = self.read_tombstone_parent(tx, parent).await?;
        if confirmed.is_empty() {
            return Ok(());
        }
        if confirmed
            .iter()
            .any(|row| row.home_identity != home_identity)
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let rows = confirmed
            .iter()
            .map(tombstone_bson)
            .collect::<Result<Vec<_>, _>>()?;
        self.update_dir_tombstones(
            tx,
            parent,
            doc! {"$pull": {PENDING_DIR_TOMBSTONES: {"$in": rows}}},
        )
        .await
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
        let row = self
            .sandboxes
            .find_one(doc! {
                "_id": id,
                "owner": expected.sandbox.owner.as_str(),
                "ledger_maintenance": {"$exists": false},
            })
            .session(tx)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
        let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let original = expected.sandbox;
        if current.owner != original.owner
            || current.revision != original.revision
            || current.status != original.status
            || current.status == layer2_core::sandbox::SandboxStatus::Retired
            || current.lifecycle.home != original.lifecycle.home
        {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let home_identity = current
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(ApplyError::Domain(SandboxStoreError::SandboxNotReady))?
            .identity()
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        Ok((row, home_identity))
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

fn parse_dir_tombstones(
    rows: Option<&Bson>,
    home_identity: &str,
) -> Result<Vec<DirTombstone>, ApplyError> {
    let Some(rows) = rows else {
        return Ok(Vec::new());
    };
    let rows = rows.as_array().ok_or_else(|| {
        ApplyError::Domain(SandboxStoreError::Corrupt(
            "directory tombstones are not an array".into(),
        ))
    })?;
    let mut pending = Vec::new();
    for row in rows {
        let tombstone: DirTombstone = mongodb::bson::deserialize_from_bson(row.clone())
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        if tombstone.home_identity == home_identity {
            validate_incarnation_path(&tombstone.incarnation_id, &tombstone.path)?;
            pending.push(tombstone);
        }
    }
    Ok(pending)
}

fn tombstone_bson(row: &DirTombstone) -> Result<Bson, ApplyError> {
    mongodb::bson::serialize_to_bson(row)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
}

fn validate_incarnation_path(incarnation_id: &str, path: &str) -> Result<(), ApplyError> {
    let valid = !incarnation_id.is_empty()
        && !incarnation_id.chars().any(char::is_control)
        && !path.chars().any(char::is_control)
        && path.strip_prefix("/home/cma/").is_some_and(|relative| {
            relative
                .split('/')
                .all(|name| !matches!(name, "" | "." | ".."))
        });
    if !valid {
        return Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
            "directory tombstone requires an exact home path and incarnation",
        )));
    }
    Ok(())
}

fn tombstone_guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(message))
        }
    }
}
