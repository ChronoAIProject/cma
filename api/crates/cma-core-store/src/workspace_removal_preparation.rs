//! Qualify Workspace removal and stage its numbered lease in the caller transaction.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, OpExecPhase},
    store::SandboxStoreError,
    Sandbox, SandboxStatus, Workspace, WorkspaceStatus,
};
use layer2_core::{SubjectId, WorkspaceId};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use crate::sandbox_storage::signed;
use crate::work_claim_authority::workspace_claim;
use crate::work_lease_update::workspace_matches;
use crate::work_schema::envelope::query;
use crate::workspace_admission_retry::ApplyError;
use crate::workspace_prepare_recovery::RecoveryPort;
use crate::workspace_removal_children::RemovalChildren;
use crate::workspaces::read_workspace;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

/// What the application lends beside its parent lock and its readers: the two writes of a removal.
pub trait RemovalPort: RecoveryPort {
    /// The Sandbox field of a native retirement that is under way.
    const RETIREMENT_ACTION: &'static str;
    /// Write the new removal and its numbered lease.
    fn stage_removal<'a>(
        &'a self,
        session: &'a mut ClientSession,
        workspace: &'a mut Workspace,
        predecessor: &'a Document,
        previous: Option<&'a ActiveOpLease>,
        children: &'a RemovalChildren,
        now: &'a str,
    ) -> BoxFuture<'a, Result<ActiveOpLease, ApplyError>>;
    /// Write the removed Workspace under its lease.
    fn settle_removal<'a>(
        &'a self,
        session: &'a mut ClientSession,
        workspace: Workspace,
        lease: &'a ActiveOpLease,
        now: &'a str,
    ) -> BoxFuture<'a, Result<Workspace, ApplyError>>;
}

/// The Workspace after this transaction and, under a Paused Sandbox, what still has to be settled.
pub struct PreparedWorkspaceRemoval {
    pub workspace: Workspace,
    pub paused: Option<Box<PausedWorkspaceRemoval>>,
}

impl PreparedWorkspaceRemoval {
    fn complete(workspace: Workspace) -> Self {
        Self {
            workspace,
            paused: None,
        }
    }
}

/// The locked records of a removal under a Paused Sandbox.
pub struct PausedWorkspaceRemoval {
    pub lease: ActiveOpLease,
    pub parent: Sandbox,
    pub parent_fence: u64,
    pub children: RemovalChildren,
}

pub async fn prepare_removal<P: RemovalPort>(
    store: &CoreStore,
    session: &mut ClientSession,
    port: &P,
    id: &WorkspaceId,
    owner: &SubjectId,
    now: &str,
    claimed: Option<&Workspace>,
) -> Result<PreparedWorkspaceRemoval, ApplyError> {
    let document = store
        .workspace_rows()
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
    if claimed.is_some_and(|claim| !removing || !workspace_matches(Some(&workspace), claim)) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    if workspace.status == WorkspaceStatus::Removed {
        return Ok(PreparedWorkspaceRemoval::complete(workspace));
    }
    let parent_row = store
        .sandboxes()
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
        return Ok(PreparedWorkspaceRemoval::complete(workspace));
    }
    let parent_row = parent_row.ok_or(ApplyError::Domain(SandboxStoreError::SandboxNotReady))?;
    let parent = P::read_sandbox(&parent_row).map_err(ApplyError::Domain)?;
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

    let children = port.children(&workspace, session).await?;
    if removing
        && !children.matches_admitted(document.get_document("workspace_removal_victims").ok())
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let retired = parent.status == SandboxStatus::Retired;
    if retired
        && (!children.is_terminal()
            || parent.retired_at.is_none()
            || parent.runtime.is_some()
            || parent.in_flight_operation().is_some()
            || parent.lifecycle.runtime_provision.is_some()
            || parent.retirement_archive_pending()
            || parent.validate().is_err())
    {
        return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
    }
    let paused_fence = if parent.status == SandboxStatus::Paused {
        let Some(op_fence) = parent
            .workspace_offline_pause_fence()
            .filter(|_| children.can_settle_offline())
        else {
            if removing {
                return Ok(PreparedWorkspaceRemoval::complete(workspace));
            }
            return Err(ApplyError::Domain(
                SandboxStoreError::WorkspaceRemovalSandboxPaused,
            ));
        };
        Some(op_fence)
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
    if removing
        && (previous.is_none()
            || paused_fence.is_some()
                && !children.is_terminal()
                && previous
                    .as_ref()
                    .is_some_and(|lease| lease.phase != OpExecPhase::Executing))
    {
        return Ok(PreparedWorkspaceRemoval::complete(workspace));
    }
    if retired || paused_fence.is_some() {
        lock_offline_removal_records::<P>(store, &workspace, &parent, &children, session).await?;
    } else {
        port.lock_parent(workspace.sandbox_id.as_str(), session)
            .await?;
    }
    lock_workspace(store, &workspace, claimed, session).await?;
    let lease = if removing {
        previous.ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?
    } else {
        port.stage_removal(
            session,
            &mut workspace,
            &document,
            previous.as_ref(),
            &children,
            now,
        )
        .await?
    };
    if !workspace.has_valid_removal_lease(&lease) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    if let Some(parent_fence) = paused_fence {
        return Ok(PreparedWorkspaceRemoval {
            workspace,
            paused: Some(Box::new(PausedWorkspaceRemoval {
                lease,
                parent,
                parent_fence,
                children,
            })),
        });
    }
    if retired {
        workspace = port.settle_removal(session, workspace, &lease, now).await?;
    }
    Ok(PreparedWorkspaceRemoval::complete(workspace))
}

async fn lock_workspace(
    store: &CoreStore,
    workspace: &Workspace,
    claim: Option<&Workspace>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let mut filter = workspace_removal_filter(workspace)?;
    if let Some(claimed) = claim {
        let custody = workspace_claim(claimed).map_err(ApplyError::Domain)?;
        filter = doc! {"$and": [filter, custody]};
    }
    let locked = store
        .workspace_rows()
        .update_one(
            query(filter),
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

async fn lock_offline_removal_records<P: RemovalPort>(
    store: &CoreStore,
    workspace: &Workspace,
    parent: &Sandbox,
    children: &RemovalChildren,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let mut parent_filter = doc! {
        "_id": parent.id.as_str(), "owner": parent.owner.as_str(), "status": parent.status.name(),
        "revision": signed(parent.revision, "offline removal parent revision")
            .map_err(|detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail)))?,
        "ledger_maintenance": {"$exists": false},
    };
    if parent.status == SandboxStatus::Paused {
        parent_filter.insert("channel_reuse_cleanup_execution", doc! {"$exists": false});
        parent_filter.insert(P::RETIREMENT_ACTION, doc! {"$exists": false});
    }
    lock_removal_record(&store.sandboxes(), parent_filter, session).await?;
    children
        .lock(&store.agents(), &store.worktree_rows(), workspace, session)
        .await
}

async fn lock_removal_record(
    collection: &Collection<Document>,
    filter: Document,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let locked = collection
        .update_one(filter, doc! {"$inc": {"removal_lock_fence": 1_i64}})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if locked.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(())
}
