//! Retained directory tombstone evidence for guarded Workspace removal.

use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, Sandbox, SandboxStatus, Workspace, Worktree,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use serde::{Deserialize, Serialize};

use crate::workspace_admission_retry::ApplyError;

pub const PENDING_DIR_TOMBSTONES: &str = "pending_dir_tombstones";

/// The parent and current operation fence observed in the caller's transaction.
pub struct TombstoneParent<'a> {
    pub sandbox: &'a Sandbox,
    pub op_fence: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncarnationPath {
    pub incarnation_id: String,
    pub path: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirTombstone {
    pub home_identity: String,
    pub incarnation_id: String,
    pub path: String,
}

pub fn removal_tombstones<'a>(
    workspace: &Workspace,
    agents: impl IntoIterator<Item = &'a Agent>,
    worktrees: impl IntoIterator<Item = &'a Worktree>,
) -> Result<Vec<IncarnationPath>, ApplyError> {
    Ok(workspace
        .removal_directory_paths(agents, worktrees)
        .map_err(ApplyError::Domain)?
        .into_iter()
        .map(|(incarnation_id, path)| IncarnationPath {
            incarnation_id,
            path,
        })
        .collect())
}

pub fn append_dir_tombstones(
    home_identity: &str,
    incarnation_paths: &[IncarnationPath],
) -> Result<Option<Document>, ApplyError> {
    let mut paths = incarnation_paths.iter().collect::<Vec<_>>();
    paths.sort_unstable();
    paths.dedup();
    if paths.is_empty() {
        return Ok(None);
    }
    let rows = paths
        .into_iter()
        .map(|path| {
            validate_incarnation_path(&path.incarnation_id, &path.path)?;
            tombstone_bson(&DirTombstone {
                home_identity: home_identity.to_owned(),
                incarnation_id: path.incarnation_id.clone(),
                path: path.path.clone(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(
        doc! {"$addToSet": {PENDING_DIR_TOMBSTONES: {"$each": rows}}},
    ))
}

pub fn clear_dir_tombstones(
    home_identity: &str,
    confirmed: &[DirTombstone],
) -> Result<Option<Document>, ApplyError> {
    if confirmed.is_empty() {
        return Ok(None);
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
    Ok(Some(
        doc! {"$pull": {PENDING_DIR_TOMBSTONES: {"$in": rows}}},
    ))
}

pub async fn read_tombstone_parent(
    rows: &Collection<Document>,
    tx: &mut ClientSession,
    expected: &TombstoneParent<'_>,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
) -> Result<(Document, String), ApplyError> {
    let id = expected.sandbox.id.as_str();
    let row = rows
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
        || current.status == SandboxStatus::Retired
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

pub fn parse_dir_tombstones(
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
