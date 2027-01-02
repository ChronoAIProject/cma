//! A worker's execution-policy save fences its parent in the same transaction.

use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    check_fence, lifecycle_admission_filter, transition_with_fence, FenceCheck, GuardedWriteError,
    TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    store::SandboxStoreError, Sandbox, SandboxEventKind, TypedFailure, Workspace, WorkspaceStatus,
};
use mongodb::{bson::doc, options::ReadConcern};

use crate::store::sandbox_mongo::{
    commit_transaction, signed, start_transaction, CommitOutcome, MongoSandboxStore,
};
use crate::store::workspace_admission::{
    commit::live_workspace_operation_claim, lock_sandbox, ApplyError,
};
use crate::store::workspace_prepare_recovery::DISCARDED_INITIALIZATION_LEASE;

pub(in crate::store) mod displacement;
mod save;
pub(in crate::store) use save::save;

pub(in crate::store) enum WorkspaceEffect {
    Initialized(Box<Workspace>),
    InitializationDiscarded,
    Removed,
}

pub(in crate::store) fn effect_parent_status(
    workspace: &Workspace,
    parent: &Sandbox,
) -> Result<&'static str, SandboxStoreError> {
    use layer2_core::sandbox::SandboxStatus;

    if !parent.credential.delivered
        || parent.lifecycle.checkpoint_capture.is_some()
        || parent.retirement_archive_pending()
    {
        return Err(SandboxStoreError::Conflict);
    }
    if parent.status == SandboxStatus::Active || workspace.profile_bootstrap_is_ready(parent) {
        Ok(parent.status.name())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

pub(in crate::store) async fn commit_effect(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    effect: WorkspaceEffect,
    at: &str,
) -> Result<Workspace, SandboxStoreError> {
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut tx = store.client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut tx).await.map_err(|error| {
        error
            .get_custom::<SandboxStoreError>()
            .cloned()
            .unwrap_or_else(|| unavailable(error))
    })?;
    let initialized = match publish_effect(store, &mut tx, claimed, parent, lease, effect, at).await
    {
        Ok(initialized) => initialized,
        Err(error) => {
            let _ = tx.abort_guarded().await;
            return Err(match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
            });
        }
    };
    match commit_transaction(&mut tx).await {
        CommitOutcome::Committed => Ok(initialized),
        CommitOutcome::Unknown(error) => {
            let lease_field = if initialized.status == WorkspaceStatus::Failed {
                DISCARDED_INITIALIZATION_LEASE
            } else {
                "op_lease"
            };
            let mut filter = doc! {
                "_id": initialized.id.as_str(),
                "status": initialized.status.name(),
            };
            filter.insert(format!("{lease_field}.op_id"), &lease.op_id);
            filter.insert(
                format!("{lease_field}.op_fence"),
                signed(lease.op_fence, "Workspace operation fence")
                    .map_err(SandboxStoreError::Corrupt)?,
            );
            filter.insert(format!("{lease_field}.owner_member"), &lease.owner_member);
            let row = store
                .workspaces
                .find_one(filter)
                .read_concern(ReadConcern::majority())
                .await
                .map_err(unavailable)?;
            let current = row
                .as_ref()
                .map(crate::store::workspaces::read_workspace)
                .transpose()?;
            if current.as_ref() == Some(&initialized) {
                Ok(initialized)
            } else {
                Err(unavailable(error))
            }
        }
        CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(unavailable(error)),
    }
}

pub(in crate::store) async fn fence_expired_effect(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
) -> Result<(), SandboxStoreError> {
    match fence_expired_effect_outcome(store, claimed, lease).await? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::Superseded | TransitionOutcome::StaleFence => {
            Err(SandboxStoreError::Conflict)
        }
    }
}

pub(in crate::store) async fn fence_expired_effect_outcome(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
) -> Result<TransitionOutcome, SandboxStoreError> {
    let (status, kind) = match (claimed.status, lease.op_kind) {
        (WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace) => {
            ("preparing", "create_workspace")
        }
        (WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace) => {
            ("removing", "remove_workspace")
        }
        _ => return Err(SandboxStoreError::Conflict),
    };
    if lease.phase != OpExecPhase::Executing {
        return Err(SandboxStoreError::Conflict);
    }
    let custody = crate::store::work_claim_authority::workspace_claim(claimed)?;
    let revision =
        signed(claimed.revision, "Workspace claim revision").map_err(SandboxStoreError::Corrupt)?;
    // Server time decides the deadline so a fast worker clock cannot revoke
    // otherwise valid publication.
    let guard = lifecycle_admission_filter(
        claimed.id.as_str(),
        Some(lease.op_fence),
        status,
        doc! {"$and": [custody, {
            "revision": revision,
            "op_lease.op_id": &lease.op_id,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.op_kind": kind,
            "op_lease.phase": "executing",
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "$expr": {"$and": [
                live_workspace_operation_claim(),
                {"$lte": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
            ]},
        }]},
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    let changed = store
        .workspaces
        .update_one(
            guard,
            doc! {"$set": {
                "op_lease.phase": "fencing_rollback",
                "workspace_operation_claim.phase": "fencing_rollback",
            }},
        )
        .write_concern(mongodb::options::WriteConcern::majority())
        .session(&mut session)
        .await
        .map_err(unavailable)?;
    if changed.matched_count == 1 {
        return Ok(TransitionOutcome::Applied);
    }
    classify_guard_miss(store, &mut session, claimed, lease)
        .await
        .map_err(|error| match error {
            GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
            GuardedWriteError::Mongo(error) => unavailable(error),
        })
}

pub(in crate::store) async fn classify_guard_miss(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    workspace: &Workspace,
    lease: &ActiveOpLease,
) -> Result<TransitionOutcome, GuardedWriteError> {
    Ok(
        match check_fence(
            &store.workspaces,
            session,
            workspace.id.as_str(),
            lease.op_fence,
        )
        .await?
        {
            FenceCheck::StaleFence => TransitionOutcome::StaleFence,
            FenceCheck::Current | FenceCheck::Superseded => TransitionOutcome::Superseded,
        },
    )
}

/// Publish the verified Workspace effect while the runtime and operation
/// that supplied it still have custody of this Workspace.
async fn publish_effect(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    claimed: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    effect: WorkspaceEffect,
    at: &str,
) -> Result<Workspace, ApplyError> {
    let domain = ApplyError::Domain;
    let now = mongodb::bson::DateTime::parse_rfc3339_str(at)
        .map_err(|_| domain(SandboxStoreError::Conflict))?
        .timestamp_millis();
    let (from, operation, terminal, mut initialized, failure) =
        match (claimed.status, lease.op_kind, effect) {
            (
                WorkspaceStatus::Preparing,
                MajorOpKind::CreateWorkspace,
                WorkspaceEffect::Initialized(workspace),
            ) => (
                "preparing",
                "create_workspace",
                WorkspaceStatus::Ready,
                *workspace,
                None,
            ),
            (
                WorkspaceStatus::Preparing,
                MajorOpKind::CreateWorkspace,
                WorkspaceEffect::InitializationDiscarded,
            ) => {
                let failure = TypedFailure {
                    class: Workspace::INITIALIZATION_DISCARDED_CLASS.into(),
                    detail: "Workspace initialization failed and its staged directory was cleared"
                        .into(),
                };
                (
                    "preparing",
                    "create_workspace",
                    WorkspaceStatus::Failed,
                    claimed.clone(),
                    Some(failure),
                )
            }
            (WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace, WorkspaceEffect::Removed) => {
                (
                    "removing",
                    "remove_workspace",
                    WorkspaceStatus::Removed,
                    claimed.clone(),
                    None,
                )
            }
            _ => return Err(domain(SandboxStoreError::Conflict)),
        };
    let reconciling_removal =
        terminal == WorkspaceStatus::Removed && lease.phase == OpExecPhase::FencingRollback;
    let requires_live_execution = terminal != WorkspaceStatus::Failed && !reconciling_removal;
    if (requires_live_execution
        && (lease.phase != OpExecPhase::Executing || now >= lease.deadline_at_ms))
        || claimed.id != initialized.id
        || claimed.sandbox_id != initialized.sandbox_id
        || claimed.owner != initialized.owner
        || claimed.name != initialized.name
        || claimed.path != initialized.path
        || claimed.revision != initialized.revision
        || claimed.sandbox_id != parent.id
        || claimed.owner != parent.owner
    {
        return Err(domain(SandboxStoreError::Conflict));
    }
    let id = claimed.id.as_str();
    let fence = check_fence(&store.workspaces, tx, id, lease.op_fence)
        .await
        .map_err(guard_error)?;
    if fence != FenceCheck::Current {
        return Err(domain(SandboxStoreError::Conflict));
    }
    lock_sandbox(store, parent.id.as_str(), tx).await?;
    let parent_row = store
        .sandboxes
        .find_one(doc! {"_id": parent.id.as_str()})
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
    let current = crate::store::sandboxes::read_sandbox(&parent_row).map_err(domain)?;
    effect_parent_status(claimed, &current).map_err(domain)?;
    if current.owner != parent.owner
        || current.status != parent.status
        || current.credential.key_generation != parent.credential.key_generation
        || current.runtime != parent.runtime
        || current.lifecycle.home != parent.lifecycle.home
        || current.lifecycle.runtime_generation_high_water
            != parent.lifecycle.runtime_generation_high_water
        || current.lifecycle.checkpoint_capture.is_some()
        || current.retirement_archive_pending()
    {
        return Err(domain(SandboxStoreError::Conflict));
    }
    let target = crate::store::workspace_admission::commit::effect_runtime_target(lease, parent)
        .map_err(domain)?;
    let mut time_guards = vec![doc! {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.lease_until_ms"]}];
    if requires_live_execution {
        time_guards.push(doc! {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]});
    }
    let work = crate::store::work_claim_authority::workspace_claim(claimed).map_err(domain)?;
    let revision = signed(claimed.revision, "Workspace publication revision")
        .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?;
    let publication_filter = lifecycle_admission_filter(
        id,
        Some(lease.op_fence),
        from,
        doc! {"$and": [work, {
            "revision": revision,
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_kind": operation,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.phase": mongodb::bson::serialize_to_bson(&lease.phase)
                .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?,
            "workspace_effect_target": target,
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "$expr": {"$and": time_guards},
        }]},
    )
    .map_err(guard_error)?;
    let row = store
        .workspaces
        .find_one(publication_filter.clone())
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(|| domain(SandboxStoreError::Conflict))?;
    let current = crate::store::workspaces::read_workspace(&row).map_err(domain)?;
    if !crate::store::work_lease_update::workspace_matches(Some(&current), claimed) {
        return Err(domain(SandboxStoreError::Conflict));
    }
    if terminal == WorkspaceStatus::Removed {
        let children =
            crate::store::workspace_admission::commit::read_removal_children(store, claimed, tx)
                .await?;
        if !children.is_terminal()
            || !children.matches_admitted(row.get_document("workspace_removal_victims").ok())
        {
            return Err(domain(SandboxStoreError::Conflict));
        }
        children
            .lock(&store.agents, &store.worktrees, claimed, tx)
            .await?;
    }
    initialized.work.reset_schedule(at.to_owned());
    initialized.hydrate_operation_lease(None);
    if lease.op_kind == MajorOpKind::CreateWorkspace {
        initialized.settle_prepare_recovery(&lease.op_id, failure.as_ref());
    }
    initialized
        .transition(terminal, at.to_owned(), failure.clone())
        .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let mut fields =
        crate::store::workspaces::workspace_replacement_fields(&initialized).map_err(domain)?;
    if terminal == WorkspaceStatus::Failed {
        let previous = row
            .get_document("op_lease")
            .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
        fields.insert(DISCARDED_INITIALIZATION_LEASE, previous.clone());
        let updated = store.workspaces.update_one(publication_filter, doc! {
            "$set": fields,
            "$unset": {
                "op_lease": "", "workspace_operation_claim": "", "workspace_effect_target": "",
                (crate::store::workspace_admission::commit::WORKSPACE_PREDECESSOR_POD): "",
            },
        }).session(&mut *tx).await.map_err(ApplyError::Driver)?;
        if updated.matched_count != 1 {
            return Err(domain(SandboxStoreError::Conflict));
        }
    } else {
        let outcome = transition_with_fence(
            &store.workspaces,
            tx,
            id,
            lease.op_fence,
            from,
            doc! {"$set":fields, "$unset": {
                (crate::store::workspace_admission::commit::WORKSPACE_PREDECESSOR_POD): "",
            }},
        )
        .await
        .map_err(guard_error)?;
        if outcome != TransitionOutcome::Applied {
            return Err(domain(SandboxStoreError::Conflict));
        }
    }
    let workspace_id = initialized.id.clone();
    let event = if terminal == WorkspaceStatus::Ready {
        SandboxEventKind::WorkspaceReady {
            workspace_id,
            resolved_commit: initialized.resolved_commit.clone().ok_or_else(|| {
                domain(SandboxStoreError::Corrupt(
                    "initialized Workspace commit is missing".into(),
                ))
            })?,
        }
    } else if let Some(failure) = failure {
        SandboxEventKind::WorkspaceFailed {
            workspace_id,
            failure,
        }
    } else {
        SandboxEventKind::WorkspaceRemoved { workspace_id }
    };
    crate::store::sandbox_events::append_in_transaction(
        store,
        tx,
        &parent.id,
        at.to_owned(),
        event,
    )
    .await?;
    Ok(initialized)
}

pub(in crate::store) fn guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(detail) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(detail))
        }
    }
}
