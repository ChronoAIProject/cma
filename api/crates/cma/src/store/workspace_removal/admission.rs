//! Qualify Workspace removal and stage its numbered lease in the caller transaction.

use super::*;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::workspace_admission::commit::{
    read_removal_children, settle_paused_workspace_removal,
};
use crate::store::workspace_admission::lock_sandbox;
use crate::store::workspace_worker_store::cascade::stage_child_controls;

use crate::store::workspaces::{read_workspace, workspace_replacement_fields};
use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
use layer2_core::ids::{SubjectId, WorkspaceId};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Workspace, WorkspaceStatus};

pub(in crate::store) enum PreparedWorkspaceRemoval {
    Complete(Workspace),
    Paused(Box<PausedWorkspaceRemoval>),
}

pub(in crate::store) struct PausedWorkspaceRemoval {
    pub(in crate::store) workspace: Workspace,
    pub(in crate::store) lease: ActiveOpLease,
    pub(in crate::store) parent: Sandbox,
    pub(in crate::store) parent_fence: u64,
    pub(in crate::store) children: RemovalChildren,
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
        return Ok(PreparedWorkspaceRemoval::Complete(workspace));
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
        return Ok(PreparedWorkspaceRemoval::Complete(workspace));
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
        let home_retained = parent
            .lifecycle
            .home
            .as_ref()
            .is_some_and(|home| home.attachment().is_some());
        let current_fence = paused_parent_fence(&parent_row);
        let Some(op_fence) = current_fence.filter(|_| {
            home_retained
                && parent.runtime.is_none()
                && parent.in_flight_operation().is_none()
                && parent.lifecycle.runtime_provision.is_none()
                && !parent.retirement_archive_pending()
                && children.can_settle_offline()
        }) else {
            if removing {
                return Ok(PreparedWorkspaceRemoval::Complete(workspace));
            }
            return Err(ApplyError::Domain(SandboxStoreError::SandboxNotReady));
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
        return Ok(PreparedWorkspaceRemoval::Complete(workspace));
    }
    if retired || paused_fence.is_some() {
        crate::store::workspace_admission::lock_offline_removal_records(
            store, &workspace, &parent, &children, session,
        )
        .await?;
    } else {
        lock_sandbox(store, workspace.sandbox_id.as_str(), session).await?;
    }
    lock_workspace(store, &workspace, claimed, session).await?;
    if let (true, Some(lease)) = (removing, &previous) {
        return finish_or_stage_paused(
            store,
            session,
            workspace,
            lease.clone(),
            parent,
            paused_fence,
            children,
            now,
        )
        .await;
    }
    workspace
        .transition(WorkspaceStatus::Removing, now.to_string(), None)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    workspace.work.reset_schedule(now.to_string());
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
        doc! {"$set": fields, "$unset": {"workspace_effect_target": "", "workspace_operation_claim": ""}},
    )
    .await
    .map_err(tombstone_guard_error)?
    {
        PreemptionOutcome::Applied { fence } if fence == lease.op_fence => {
            finish_or_stage_paused(
                store, session, workspace, lease, parent, paused_fence, children, now,
            )
            .await
        }
        _ => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    }
}

async fn finish_or_stage_paused(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    workspace: Workspace,
    lease: ActiveOpLease,
    parent: Sandbox,
    paused_fence: Option<u64>,
    children: RemovalChildren,
    at: &str,
) -> Result<PreparedWorkspaceRemoval, ApplyError> {
    if lease.op_kind != MajorOpKind::RemoveWorkspace {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    if let Some(parent_fence) = paused_fence {
        return Ok(PreparedWorkspaceRemoval::Paused(Box::new(
            PausedWorkspaceRemoval {
                workspace,
                lease,
                parent,
                parent_fence,
                children,
            },
        )));
    }
    let workspace = if parent.status == SandboxStatus::Retired {
        crate::store::workspace_admission::commit::settle_workspace_removal(
            store, session, workspace, &lease, at,
        )
        .await?
    } else {
        workspace
    };
    Ok(PreparedWorkspaceRemoval::Complete(workspace))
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
    let prepared = scope
        .prepare_workspace_removal(store, id, owner, at, claimed)
        .await?;
    let prepared = match prepared {
        PreparedWorkspaceRemoval::Complete(workspace) => return Ok(workspace),
        PreparedWorkspaceRemoval::Paused(prepared) => prepared,
    };

    stage_child_controls(
        store,
        &mut scope,
        &prepared.lease,
        prepared.parent.status,
        &prepared.children.agents,
        at,
    )
    .await?;
    let session = scope.release();
    let children = read_removal_children(store, &prepared.workspace, session).await?;
    if children.identities() != prepared.children.identities() || !children.is_terminal() {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    settle_paused_workspace_removal(
        store,
        session,
        prepared.workspace,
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
