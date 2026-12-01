//! A worker's execution-policy save fences its parent in the same transaction.

use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    check_fence, preempt_with_fence, transition_with_fence, FenceCheck, GuardedWriteError,
    PreemptionOutcome, TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    store::SandboxStoreError, Sandbox, SandboxEventKind, TypedFailure, Workspace, WorkspaceStatus,
    WorkspaceWorkStep,
};
use mongodb::{bson::doc, options::ReadConcern};

use super::{retry_workspace_write, workspace_deadline, FenceError};

use crate::store::sandbox_mongo::{
    commit_transaction, signed, start_transaction, CommitOutcome, MongoSandboxStore,
    DOCUMENT_SCHEMA_VERSION,
};
use crate::store::workspace_admission::{lock_sandbox, ApplyError};

/// Confirm or transfer the Op 2 lease in the transaction publishing worker custody.
pub(in crate::store) async fn claim_operation(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    workspace: &Workspace,
) -> Result<bool, ApplyError> {
    let domain = ApplyError::Domain;
    let work = workspace
        .work
        .lease
        .as_ref()
        .ok_or(domain(SandboxStoreError::Conflict))?;
    let holder = &work.holder;
    let id = workspace.id.as_str();
    let row = store
        .workspaces
        .find_one(doc! {"_id": id})
        .projection(doc! {
            "op_lease": 1,
            "workspace_operation_claim": 1,
            "claim_time_ms": {"$toLong": "$$NOW"},
        })
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(domain(SandboxStoreError::Conflict))?;
    let now = row
        .get_i64("claim_time_ms")
        .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let (lease, preempt) = match row.get("op_lease") {
        None => {
            use crate::store::workspace_admission::commit::legacy_initialize_candidate;
            if row.contains_key("workspace_operation_claim")
                || !legacy_initialize_candidate(workspace)
                || work.fence != 1
            {
                return Ok(false);
            }
            // A first-ever work claim proves no split preparation was dispatched.
            let lease = ActiveOpLease::successor(
                None,
                format!("workspace:{}:create", workspace.id),
                MajorOpKind::CreateWorkspace,
                holder.clone(),
                now,
            )
            .ok_or(domain(SandboxStoreError::Conflict))?;
            (lease, true)
        }
        Some(value) => {
            let incumbent: ActiveOpLease = mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
            let expected_kind = match workspace.status {
                WorkspaceStatus::Preparing => MajorOpKind::CreateWorkspace,
                WorkspaceStatus::Removing => MajorOpKind::RemoveWorkspace,
                _ => return Ok(false),
            };
            if incumbent.op_kind != expected_kind {
                return Ok(false);
            }
            if incumbent.lease_until_ms > now {
                if incumbent.owner_member != *holder
                    || row.contains_key("workspace_operation_claim")
                {
                    return Ok(false);
                }
                (incumbent, false)
            } else {
                let takeover = if incumbent.owner_member == *holder {
                    incumbent.reacquire_expired(now)
                } else {
                    incumbent.take_over(holder.clone(), now)
                }
                .ok_or(domain(SandboxStoreError::Conflict))?;
                (takeover, true)
            }
        }
    };
    let mut claim = mongodb::bson::serialize_to_document(&lease)
        .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let operation = claim.clone();
    claim.remove("lease_until_ms");
    claim.insert(
        "work_fence",
        signed(work.fence, "Workspace work fence")
            .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?,
    );
    let update = doc! {"$set": {"workspace_operation_claim": claim}};
    if preempt {
        return Ok(matches!(
            preempt_with_fence(&store.workspaces, tx, id, operation, update)
                .await
                .map_err(guard_error)?,
            PreemptionOutcome::Applied { fence } if fence == lease.op_fence
        ));
    }
    let bound = store
        .workspaces
        .update_one(doc! {"_id":id}, update)
        .session(tx)
        .await
        .map_err(ApplyError::Driver)?;
    Ok(bound.matched_count == 1)
}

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
    start_transaction(&mut tx).await.map_err(unavailable)?;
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
            let row = store
                .workspaces
                .find_one(doc! {
                    "_id": initialized.id.as_str(),
                    "op_lease.op_id": &lease.op_id,
                    "op_lease.op_fence": signed(lease.op_fence, "Workspace operation fence")
                        .map_err(SandboxStoreError::Corrupt)?,
                    "op_lease.owner_member": &lease.owner_member,
                    "status": mongodb::bson::serialize_to_bson(&initialized.status)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
                })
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
    let fence =
        signed(lease.op_fence, "Workspace operation fence").map_err(SandboxStoreError::Corrupt)?;
    let revision =
        signed(claimed.revision, "Workspace claim revision").map_err(SandboxStoreError::Corrupt)?;
    // The update keeps the resource and operation fences. Server time decides
    // the deadline so a fast worker clock cannot revoke valid publication.
    let changed = store
        .workspaces
        .update_one(
            doc! {"$and": [custody, {
                "_id": claimed.id.as_str(),
                "revision": revision,
                "status": status,
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": fence,
                "op_lease.owner_member": &lease.owner_member,
                "op_lease.op_kind": kind,
                "op_lease.phase": "executing",
                "op_lease.deadline_at_ms": lease.deadline_at_ms,
                "$expr": {"$and": [
                    {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
                    {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                    {"$lte": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
                ]},
            }]},
            doc! {"$set": {
                "op_lease.phase": "fencing_rollback",
                "workspace_operation_claim.phase": "fencing_rollback",
            }},
        )
        .write_concern(mongodb::options::WriteConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    if changed.matched_count != 1 {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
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
                    class: crate::store::workspaces::WORKSPACE_INITIALIZATION_DISCARDED.into(),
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
    let row = store
        .workspaces
        .find_one(doc! {"$and": [work, {
            "_id": id,
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_kind": operation,
            "op_lease.op_fence": signed(lease.op_fence, "Workspace operation fence")
                .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.phase": mongodb::bson::serialize_to_bson(&lease.phase)
                .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?,
            "workspace_effect_target": target,
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "$expr": {"$and": time_guards},
        }]})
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
            || row.get_document("workspace_removal_victims").ok() != Some(&children.identities())
        {
            return Err(domain(SandboxStoreError::Conflict));
        }
    }
    initialized
        .work
        .schedule(WorkspaceWorkStep::None, at.to_owned());
    initialized
        .transition(terminal, at.to_owned(), failure.clone())
        .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let fields =
        crate::store::workspaces::workspace_replacement_fields(&initialized).map_err(domain)?;
    let outcome = transition_with_fence(
        &store.workspaces,
        tx,
        id,
        lease.op_fence,
        from,
        doc! {"$set":fields},
    )
    .await
    .map_err(guard_error)?;
    if outcome != TransitionOutcome::Applied {
        return Err(domain(SandboxStoreError::Conflict));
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

fn guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(detail) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(detail))
        }
    }
}

pub(in crate::store) async fn save(
    store: &MongoSandboxStore,
    current: &Workspace,
    workspace: &Workspace,
) -> Result<(), SandboxStoreError> {
    let stage = retry_stage(store.workspace_authority_retry, current, workspace);
    let observe = stage.is_some();
    let deadline = if observe {
        workspace_deadline(current)?
    } else {
        None
    };
    retry_workspace_write(deadline, stage.unwrap_or("workspace_save"), || {
        save_once(store, current.revision, workspace, observe)
    })
    .await
}

fn retry_stage(
    workspace_authority_retry: bool,
    current: &Workspace,
    workspace: &Workspace,
) -> Option<&'static str> {
    let observe = workspace_authority_retry
        && current.work.authority_protocol.is_some()
        && current.status == WorkspaceStatus::Preparing
        && matches!(
            current.work.step,
            WorkspaceWorkStep::Prepare | WorkspaceWorkStep::Setup
        );
    if !observe {
        return None;
    }
    let pin = current.work.step == workspace.work.step
        && current.work.execution.is_none()
        && workspace.work.execution.is_some();
    Some(if pin {
        "pre_effect_pin"
    } else {
        "workspace_save"
    })
}

async fn save_once(
    store: &MongoSandboxStore,
    expected: u64,
    workspace: &Workspace,
    observe_unknown: bool,
) -> Result<(), FenceError> {
    let mut session = store.client.start_session().await?;
    start_transaction(&mut session).await?;
    let outcome = async {
        super::fence_transaction(store, &mut session).await?;
        let result = store.workspaces.update_one(crate::store::work_schema::query(super::workspace(doc! {
            "_id":workspace.id.as_str(),"document_schema_version":DOCUMENT_SCHEMA_VERSION,
            "revision":signed(expected,"Workspace publication revision").map_err(SandboxStoreError::Corrupt)?,
            "channel_reuse_cleanup_execution":{"$exists":false},
            "owned_workspace_cleanup_admission_v1":{"$exists":false},
        }, workspace.id.as_str())?), crate::store::work_lease_update::replacement(
            crate::store::workspaces::workspace_replacement_fields(workspace)?))
            .session(&mut session).await?;
        if result.matched_count != 1 { return Err(SandboxStoreError::Conflict.into()); }
        Ok(())
    }.await;
    if let Err(error) = outcome {
        if let Err(abort) = session.abort_guarded().await {
            tracing::warn!(error = %abort, "Workspace publication abort was not acknowledged");
        }
        return Err(error);
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(()),
        CommitOutcome::Retry(error) => Err(FenceError::Driver(error)),
        CommitOutcome::Unknown(error) => {
            if observe_unknown {
                let durable_target_observed = observe_publication(store, workspace).await;
                tracing::warn!(
                    workspace_id = %workspace.id,
                    target_step = ?workspace.work.step,
                    target_revision = workspace.revision,
                    durable_target_observed,
                    "Workspace publication commit remained unknown"
                );
            }
            // Readback is evidence for recovery. The current caller must not
            // dispatch another effect after an unresolved commit.
            Err(SandboxStoreError::Unavailable(error.to_string()).into())
        }
        CommitOutcome::Failed(error) => {
            Err(SandboxStoreError::Unavailable(error.to_string()).into())
        }
    }
}

async fn observe_publication(store: &MongoSandboxStore, workspace: &Workspace) -> bool {
    let stored = store
        .workspaces
        .find_one(doc! {"_id":workspace.id.as_str()})
        .read_concern(ReadConcern::majority())
        .await
        .ok()
        .flatten()
        .and_then(|row| crate::store::workspaces::read_workspace(&row).ok());
    crate::store::work_lease_update::workspace_matches(stored.as_ref(), workspace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::profiles::{
        WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    };
    use layer2_core::sandbox::store::WorkAuthorityProtocol;
    use layer2_core::sandbox::{
        ProvisioningExecution, WorkspaceOrigin, WorkspaceSource, WorkspaceWorkState,
    };
    use layer2_core::{SandboxId, SubjectId, WorkspaceId, WorkspaceProfileId};

    fn sample_workspace(status: WorkspaceStatus, step: WorkspaceWorkStep) -> Workspace {
        let mut work = WorkspaceWorkState::new(step, "2026-09-05T00:01:00Z".into());
        work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
        Workspace {
            id: WorkspaceId("wks_retry_stage".into()),
            sandbox_id: SandboxId("sbx_retry_stage".into()),
            owner: SubjectId("owner".into()),
            origin: WorkspaceOrigin::Manual,
            profile: WorkspaceProfileSnapshot {
                id: WorkspaceProfileId("wkp_retry_stage".into()),
                revision: 1,
                digest: "d".repeat(64),
                content: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "project".into(),
                    },
                    name: "project".into(),
                    setup_commands: vec![],
                    agent_profiles: vec![],
                },
            },
            name: "project".into(),
            path: "/home/cma/project".into(),
            source: WorkspaceSource::Empty,
            resolved_commit: None,
            status,
            work,
            next_worktree_number: 1,
            created_at: "2026-09-05T00:00:00Z".into(),
            ready_at: None,
            failed: None,
            removed_at: None,
            revision: 2,
        }
    }

    #[test]
    fn retry_stage_covers_pin_and_other_observed_preparing_saves() {
        for step in [WorkspaceWorkStep::Prepare, WorkspaceWorkStep::Setup] {
            let unpinned = sample_workspace(WorkspaceStatus::Preparing, step);
            let mut pinned = unpinned.clone();
            pinned.work.execution = Some(ProvisioningExecution::default());
            pinned.revision += 1;
            assert_eq!(
                retry_stage(true, &unpinned, &pinned),
                Some("pre_effect_pin")
            );

            let mut retried = pinned.clone();
            retried.work.attempts += 1;
            retried.revision += 1;
            assert_eq!(retry_stage(true, &pinned, &retried), Some("workspace_save"));
        }

        let mut prepare = sample_workspace(WorkspaceStatus::Preparing, WorkspaceWorkStep::Prepare);
        prepare.work.execution = Some(ProvisioningExecution::default());
        let mut setup = prepare.clone();
        setup.work.step = WorkspaceWorkStep::Setup;
        setup.revision += 1;
        assert_eq!(retry_stage(true, &prepare, &setup), Some("workspace_save"));
    }

    #[test]
    fn retry_stage_returns_none_when_disabled_or_not_observed_preparing_work() {
        let unpinned = sample_workspace(WorkspaceStatus::Preparing, WorkspaceWorkStep::Prepare);
        let mut pinned = unpinned.clone();
        pinned.work.execution = Some(ProvisioningExecution::default());
        pinned.revision += 1;

        assert_eq!(retry_stage(false, &unpinned, &pinned), None);

        let mut legacy = unpinned.clone();
        legacy.work.authority_protocol = None;
        assert_eq!(retry_stage(true, &legacy, &pinned), None);

        for (status, step) in [
            (WorkspaceStatus::Removing, WorkspaceWorkStep::Remove),
            (
                WorkspaceStatus::Preparing,
                WorkspaceWorkStep::RecoverPrepare,
            ),
            (WorkspaceStatus::Ready, WorkspaceWorkStep::None),
            (WorkspaceStatus::Failed, WorkspaceWorkStep::None),
            (WorkspaceStatus::Removed, WorkspaceWorkStep::None),
        ] {
            let current = sample_workspace(status, step);
            let mut next = current.clone();
            next.revision += 1;
            assert_eq!(retry_stage(true, &current, &next), None);
        }
    }
}
