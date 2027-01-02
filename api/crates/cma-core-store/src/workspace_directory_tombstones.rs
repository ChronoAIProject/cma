//! Retained directory tombstone evidence for guarded Workspace removal.

use layer2_core::sandbox::{store::SandboxStoreError, Agent, Sandbox, Workspace, Worktree};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};
use serde::{Deserialize, Serialize};

use crate::workspace_admission_retry::ApplyError;

pub const PENDING_DIR_TOMBSTONES: &str = "pending_dir_tombstones";

pub mod rules;
use rules::{
    select_pending_tombstones, tombstone_clear_plan, tombstone_home_matches, tombstone_input,
    tombstone_parent_matches, tombstone_path_allowed, TombstoneClear, TombstoneInput,
    TombstoneParentFacts,
};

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

// formal: no decision — Forward the exact victim iterators and turn each retained path into its BSON carrier.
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

// formal: core — Append sorted unique paths from the already fenced home. | BSON Document | Keep the original ordered validation and literal add-to-set encoding. | workspace_directory_tombstones::rules::tombstone_path_allowed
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
    let mut rows = Vec::with_capacity(paths.len());
    for path in paths {
        validate_incarnation_path(&path.incarnation_id, &path.path)?;
        rows.push(tombstone_bson(&DirTombstone {
            home_identity: home_identity.to_owned(),
            incarnation_id: path.incarnation_id.clone(),
            path: path.path.clone(),
        })?);
    }
    Ok(Some(
        doc! {"$addToSet": {PENDING_DIR_TOMBSTONES: {"$each": rows}}},
    ))
}

// formal: core — Authorize the complete original list before encoding the exact pull. | BSON Document | Borrow each acknowledged Home, incarnation and path, then encode only the selected records. | workspace_directory_tombstones::rules::tombstone_clear_plan
pub fn clear_dir_tombstones(
    home_identity: &str,
    confirmed: &[DirTombstone],
) -> Result<Option<Document>, ApplyError> {
    let entries = confirmed
        .iter()
        .map(|row| (row.home_identity.as_str(), row.incarnation_id.as_str(), row.path.as_str()))
        .collect::<Vec<_>>();
    let selected = match tombstone_clear_plan(home_identity, &entries) {
        TombstoneClear::Empty => return Ok(None),
        TombstoneClear::Conflict => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        TombstoneClear::Pull(selected) => selected,
    };
    let rows = selected
        .iter()
        .map(|&(home, incarnation, path)| tombstone_bson(&DirTombstone {
            home_identity: home.into(),
            incarnation_id: incarnation.into(),
            path: path.into(),
        }))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(
        doc! {"$pull": {PENDING_DIR_TOMBSTONES: {"$in": rows}}},
    ))
}

// formal: core — Read the original non-retired parent in the caller transaction. | BSON and Sandbox aggregate | Require owner, revision, status and retained home before obtaining its identity. | workspace_directory_tombstones::rules::tombstone_parent_matches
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
    if !tombstone_parent_matches(
        TombstoneParentFacts {
            owner: original.owner.as_str(),
            revision: original.revision,
            status: original.status.name(),
            home: &original.lifecycle.home,
        },
        TombstoneParentFacts {
            owner: current.owner.as_str(),
            revision: current.revision,
            status: current.status.name(),
            home: &current.lifecycle.home,
        },
        PartialEq::eq,
    ) {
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

// formal: core — Decode in order and retain only exact local-home paths. | BSON and Serde | tombstone_input distinguishes absence, corruption and the original array. lifecycle_execution::agent_rules::decoded_rows preserves the first failure before select_pending_tombstones retains the ordered local rows. | workspace_directory_tombstones::rules::select_pending_tombstones
pub fn parse_dir_tombstones(
    rows: Option<&Bson>,
    home_identity: &str,
) -> Result<Vec<DirTombstone>, ApplyError> {
    let observed_array = rows.map(|value| value.as_array().map(Vec::as_slice));
    let rows = match tombstone_input(observed_array) {
        TombstoneInput::Missing => return Ok(Vec::new()),
        TombstoneInput::WrongShape => {
            return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                "directory tombstones are not an array".into(),
            )));
        }
        TombstoneInput::Decode(rows) => rows,
    };
    let decoded = crate::lifecycle_execution::agent_rules::decoded_rows(rows, |row| -> Result<Option<DirTombstone>, ApplyError> {
        let tombstone: DirTombstone = mongodb::bson::deserialize_from_bson(row.clone())
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        if !tombstone_home_matches(home_identity, &tombstone.home_identity) {
            return Ok(None);
        }
        validate_incarnation_path(&tombstone.incarnation_id, &tombstone.path)?;
        Ok(Some(tombstone))
    })?;
    let observed = decoded.iter().map(Option::as_ref).collect::<Vec<_>>();
    Ok(select_pending_tombstones(&observed).into_iter().cloned().collect())
}

// formal: no decision — Encode the supplied tombstone with the BSON driver and preserve its error.
fn tombstone_bson(row: &DirTombstone) -> Result<Bson, ApplyError> {
    mongodb::bson::serialize_to_bson(row)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
}

// formal: core — Require a non-empty incarnation and an exact path under the home. | Transaction error | Turn the refusal of the proved check into the original error. | workspace_directory_tombstones::rules::tombstone_path_allowed
fn validate_incarnation_path(incarnation_id: &str, path: &str) -> Result<(), ApplyError> {
    if !tombstone_path_allowed(incarnation_id, path) {
        return Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
            "directory tombstone requires an exact home path and incarnation",
        )));
    }
    Ok(())
}
