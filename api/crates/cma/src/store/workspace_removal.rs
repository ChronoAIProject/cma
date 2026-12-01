//! Workspace removal admission under a Mongo transaction.

use cma_am_mongo_primitives::guarded::{
    check_fence, preempt_with_fence, transition_with_fence, FenceCheck, GuardedWriteError,
    PreemptionOutcome, TransitionOutcome,
};
use layer2_core::ids::{SubjectId, WorkspaceId};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus, Workspace, WorkspaceStatus, WorkspaceWorkStep};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

use super::sandbox_mongo::{signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::sandboxes::read_sandbox;
use super::workspace_admission::commit::RemovalChildren;
use super::workspace_admission::{lock_sandbox, ApplyError};
use super::workspaces::{read_workspace, workspace_replacement_fields};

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
    let mut paths = vec![IncarnationPath {
        incarnation_id: workspace.id.to_string(),
        path: workspace.path.clone(),
    }];
    let corrupt = || {
        ApplyError::Domain(SandboxStoreError::Corrupt(
            "Workspace child directory differs from its admitted identity".into(),
        ))
    };
    for worktree in children.worktrees.values() {
        if worktree
            .name
            .strip_prefix("wt-")
            .and_then(|number| number.parse::<u64>().ok())
            .is_none_or(|number| number == 0)
            || worktree.path != format!("{}/.worktrees/{}", workspace.path, worktree.name)
        {
            return Err(corrupt());
        }
        // The Workspace rename carries its exact descendant checkout and
        // Worktree metadata. Only directories outside it need their own proof.
    }
    for agent in &children.agents {
        let slot = agent.id.as_str();
        if slot.is_empty() || slot.contains('/') || matches!(slot, "." | "..") {
            return Err(corrupt());
        }
        paths.push(IncarnationPath {
            incarnation_id: agent.id.to_string(),
            path: format!("/home/cma/.cma/agents/{slot}"),
        });
    }
    Ok(paths)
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

pub(super) async fn apply_removal(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
    owner: &SubjectId,
    now: &str,
    claimed: Option<&Workspace>,
    session: &mut mongodb::ClientSession,
) -> Result<Workspace, ApplyError> {
    let document = store
        .workspaces
        .find_one(doc! { "_id": id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let mut workspace = read_workspace(&document).map_err(ApplyError::Domain)?;
    if &workspace.owner != owner {
        return Err(ApplyError::Domain(SandboxStoreError::NotFound));
    }
    let removing = workspace.status == WorkspaceStatus::Removing;
    if claimed.is_some_and(|claim| {
        !removing || !super::work_lease_update::workspace_matches(Some(&workspace), claim)
    }) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    if workspace.status == WorkspaceStatus::Removed {
        return Ok(workspace);
    }
    let parent_row = store
        .sandboxes
        .find_one(doc! { "_id": workspace.sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if removing
        && !matches!(
            parent_row
                .as_ref()
                .and_then(|row| row.get_str("status").ok()),
            Some("paused" | "retired")
        )
    {
        return Ok(workspace);
    }
    let parent_row = parent_row.ok_or(ApplyError::Domain(SandboxStoreError::SandboxNotReady))?;
    let parent = read_sandbox(&parent_row).map_err(ApplyError::Domain)?;
    if parent.owner != *owner {
        return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
    }
    if parent.lifecycle.checkpoint_capture.is_some()
        || matches!(
            parent.status,
            SandboxStatus::Pausing | SandboxStatus::Rotating
        )
    {
        return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
    }

    let children =
        super::workspace_admission::commit::read_removal_children(store, &workspace, session)
            .await?;
    if removing
        && document.get_document("workspace_removal_victims").ok() != Some(&children.identities())
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let retired = parent.status == SandboxStatus::Retired;
    if retired
        && (!children.is_terminal()
            || parent.retired_at.is_none()
            || parent.runtime.is_some()
            || parent.lifecycle.operation.is_some()
            || parent.lifecycle.runtime_provision.is_some()
            || parent.retirement_archive_pending()
            || parent.validate().is_err())
    {
        return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
    }
    let paused = if parent.status == SandboxStatus::Paused {
        let home_retained = parent
            .lifecycle
            .home
            .as_ref()
            .is_some_and(|home| home.attachment().is_some());
        let current_fence = paused_parent_fence(&parent_row);
        let Some(op_fence) = current_fence.filter(|_| children.is_terminal() && home_retained)
        else {
            if removing {
                return Ok(workspace);
            }
            return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
        };
        Some(TombstoneParent {
            sandbox: &parent,
            op_fence,
        })
    } else {
        None
    };
    let previous: Option<ActiveOpLease> = document
        .get("op_lease")
        .filter(|lease| !matches!(lease, Bson::Null))
        .cloned()
        .map(mongodb::bson::deserialize_from_bson)
        .transpose()
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    if removing && previous.is_none() {
        return Ok(workspace);
    }
    if retired || paused.is_some() {
        super::workspace_admission::lock_offline_removal_records(
            store, &workspace, &parent, &children, session,
        )
        .await?;
    } else {
        lock_sandbox(store, workspace.sandbox_id.as_str(), session).await?;
    }
    lock_workspace(store, &workspace, claimed, session).await?;
    use super::workspace_admission::commit::{
        settle_paused_workspace_removal, settle_workspace_removal,
    };
    if let (true, true, Some(lease)) = (removing, retired, &previous) {
        return settle_workspace_removal(store, session, workspace, lease, now).await;
    }
    if let (true, Some(parent), Some(lease)) = (removing, &paused, &previous) {
        return settle_paused_workspace_removal(
            store, session, workspace, lease, parent, &children, now,
        )
        .await;
    }
    workspace
        .transition(WorkspaceStatus::Removing, now.to_string(), None)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    workspace
        .work
        .schedule(WorkspaceWorkStep::Remove, now.to_string());
    let admitted_at = mongodb::bson::DateTime::parse_rfc3339_str(now)
        .map_err(|_| {
            ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                "invalid Workspace removal admission time",
            ))
        })?
        .timestamp_millis();
    let mut lease = ActiveOpLease::successor(
        previous.as_ref(),
        format!("workspace:{id}:remove:{}", workspace.revision),
        MajorOpKind::RemoveWorkspace,
        "workspace-admission".into(),
        admitted_at,
    )
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    lease.lease_until_ms = admitted_at;
    let mut fields = workspace_replacement_fields(&workspace).map_err(ApplyError::Domain)?;
    fields.insert("workspace_removal_victims", children.identities());
    match preempt_with_fence(
        &store.workspaces,
        session,
        id.as_str(),
        mongodb::bson::serialize_to_document(&lease)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?,
        doc! {"$set": fields, "$unset": {"workspace_effect_target": ""}},
    )
    .await
    .map_err(tombstone_guard_error)?
    {
        PreemptionOutcome::Applied { fence } if fence == lease.op_fence => match paused {
            Some(parent) => {
                settle_paused_workspace_removal(
                    store, session, workspace, &lease, &parent, &children, now,
                )
                .await
            }
            None if retired => {
                settle_workspace_removal(store, session, workspace, &lease, now).await
            }
            None => Ok(workspace),
        },
        _ => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    }
}

fn paused_parent_fence(row: &Document) -> Option<u64> {
    let fence = match row.get_document("op_lease").ok()?.get("op_fence")? {
        Bson::Int32(fence) => i64::from(*fence),
        Bson::Int64(fence) => *fence,
        _ => return None,
    };
    u64::try_from(fence).ok().filter(|fence| *fence > 0)
}

async fn lock_workspace(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    claim: Option<&Workspace>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let mut filter = workspace_removal_filter(workspace)?;
    if let Some(claimed) = claim {
        let custody =
            super::work_claim_authority::workspace_claim(claimed).map_err(ApplyError::Domain)?;
        filter = doc! {"$and": [filter, custody]};
    }
    let locked = store
        .workspaces
        .update_one(
            crate::store::work_schema::query(filter),
            doc! { "$inc": { "removal_lock_fence": 1_i64 } },
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if locked.matched_count == 1 {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

fn workspace_removal_filter(workspace: &Workspace) -> Result<Document, ApplyError> {
    Ok(doc! {
        "_id": workspace.id.as_str(),
        "sandbox_id": workspace.sandbox_id.as_str(),
        "owner": workspace.owner.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "owned_workspace_cleanup_admission_v1": { "$exists": false },
        "revision": signed(workspace.revision, "workspace removal revision")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
    })
}
