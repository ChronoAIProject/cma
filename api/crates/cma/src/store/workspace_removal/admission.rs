//! Qualify Workspace removal and stage its numbered lease in the caller transaction.

use super::*;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::workspace_admission::commit::{
    read_removal_children, settle_paused_workspace_removal,
};
use crate::store::workspace_admission::lock_sandbox;
use crate::store::workspace_worker_store::cascade::stage_child_controls;

use crate::store::workspaces::read_workspace;
use layer2_core::ids::{SubjectId, WorkspaceId};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::{Workspace, WorkspaceStatus};

pub(in crate::store) struct PreparedWorkspaceRemoval {
    workspace: Workspace,
    paused: Option<Box<PausedWorkspaceRemoval>>,
}

impl PreparedWorkspaceRemoval {
    fn complete(workspace: Workspace) -> Self {
        Self {
            workspace,
            paused: None,
        }
    }
}

struct PausedWorkspaceRemoval {
    lease: ActiveOpLease,
    parent: Sandbox,
    parent_fence: u64,
    children: RemovalChildren,
}

pub(in crate::store) async fn prepare_removal(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
    owner: &SubjectId,
    now: &str,
    claimed: Option<&Workspace>,
    session: &mut mongodb::ClientSession,
) -> Result<PreparedWorkspaceRemoval, ApplyError> {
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
        !removing || !crate::store::work_lease_update::workspace_matches(Some(&workspace), claim)
    }) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    if workspace.status == WorkspaceStatus::Removed {
        return Ok(PreparedWorkspaceRemoval::complete(workspace));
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
        return Ok(PreparedWorkspaceRemoval::complete(workspace));
    }
    let parent_row = parent_row.ok_or(ApplyError::Domain(SandboxStoreError::SandboxNotReady))?;
    let parent = read_sandbox(&parent_row).map_err(ApplyError::Domain)?;
    if parent.owner != *owner {
        return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
    }
    if parent.status == SandboxStatus::Active {
        parent
            .require_sandbox_epoch_receiver()
            .map_err(ApplyError::Domain)?;
    }
    if parent.lifecycle.checkpoint_capture.is_some()
        || matches!(
            parent.status,
            SandboxStatus::Pausing | SandboxStatus::Rotating
        )
    {
        return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
    }

    let children = crate::store::workspace_admission::commit::read_removal_children(
        store, &workspace, session,
    )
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
        lock_offline_removal_records(store, &workspace, &parent, &children, session).await?;
    } else {
        lock_sandbox(store, workspace.sandbox_id.as_str(), session).await?;
    }
    lock_workspace(store, &workspace, claimed, session).await?;
    let lease = if removing {
        previous.ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?
    } else {
        crate::store::workspace_admission::commit::stage_workspace_removal(
            store,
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
        workspace = crate::store::workspace_admission::commit::settle_workspace_removal(
            store, session, workspace, &lease, now,
        )
        .await?;
    }
    Ok(PreparedWorkspaceRemoval::complete(workspace))
}

async fn lock_workspace(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    claim: Option<&Workspace>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let mut filter = workspace_removal_filter(workspace)?;
    if let Some(claimed) = claim {
        let custody = crate::store::work_claim_authority::workspace_claim(claimed)
            .map_err(ApplyError::Domain)?;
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

pub(in crate::store) async fn apply_removal(
    store: &MongoSandboxStore,
    id: &WorkspaceId,
    owner: &SubjectId,
    at: &str,
    claimed: Option<&Workspace>,
    mut scope: TransactionScope<'_>,
) -> Result<Workspace, ApplyError> {
    let PreparedWorkspaceRemoval { workspace, paused } = scope
        .prepare_workspace_removal(store, id, owner, at, claimed)
        .await?;
    let Some(prepared) = paused else {
        return Ok(workspace);
    };

    let (session, children) =
        if prepared.children.agents.is_empty() && prepared.children.is_terminal() {
            (scope.release(), prepared.children)
        } else {
            Box::pin(stage_child_controls(
                store,
                &mut scope,
                &prepared.lease,
                prepared.parent.status,
                &prepared.children.agents,
                at,
            ))
            .await?;
            let session = scope.release();
            let children = read_removal_children(store, &workspace, session).await?;
            if children.identities() != prepared.children.identities() || !children.is_terminal() {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            (session, children)
        };
    settle_paused_workspace_removal(
        store,
        session,
        workspace,
        &prepared.lease,
        &TombstoneParent {
            sandbox: &prepared.parent,
            op_fence: prepared.parent_fence,
        },
        &children,
        at,
    )
    .await
}

async fn lock_offline_removal_records(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    parent: &Sandbox,
    children: &RemovalChildren,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let mut parent_filter = doc! {
        "_id": parent.id.as_str(), "owner": parent.owner.as_str(), "status": parent.status.name(),
        "revision": signed(parent.revision, "offline removal parent revision")
            .map_err(|detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail)))?,
        "ledger_maintenance": {"$exists": false},
    };
    if parent.status == SandboxStatus::Paused {
        parent_filter.insert("channel_reuse_cleanup_execution", doc! {"$exists": false});
        parent_filter.insert(
            crate::store::native_retirement_action::FIELD,
            doc! {"$exists": false},
        );
    }
    lock_removal_record(&store.sandboxes, parent_filter, session).await?;
    children.lock(store, workspace, session).await
}

async fn lock_removal_record(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    filter: mongodb::bson::Document,
    session: &mut mongodb::ClientSession,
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
