//! A worker's execution-policy save fences its parent in the same transaction.

use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    check_fence, lifecycle_admission_filter, transition_with_fence, FenceCheck, GuardedWriteError,
    TransitionOutcome,
};
use cma_operation_runner::fenced_timeout::create_workspace_guarded_publication::{
    workspace_fence_miss, workspace_locked_publication_parent_matches, workspace_rollback_fence,
    workspace_rollback_write, WorkspaceFenceMiss, WorkspaceFenceObservation,
    WorkspacePublicationParent, WorkspaceRollbackWrite,
};
use cma_operation_runner::fenced_timeout::create_workspace_publication::{
    create_workspace_publication, workspace_commit_action, workspace_commit_confirmation,
    workspace_terminal_event, CreateWorkspaceEffect, CreateWorkspacePublication,
    WorkspaceCommitAction, WorkspaceCommitObservation, WorkspacePublicationFields,
    WorkspaceReceiptLeaseField, WorkspaceTerminalEvent,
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

// formal: core — Select the exact observed parent publication status through the Runner's whole eligible-parent decision. | create_workspace_runtime::workspace_effect_parent_status_requires_current_delivered_authority
pub(in crate::store) fn effect_parent_status(
    workspace: &Workspace,
    parent: &Sandbox,
) -> Result<&'static str, SandboxStoreError> {
    cma_operation_runner::fenced_timeout::create_workspace_runtime::workspace_effect_parent_status(
        workspace.workspace_parent_policy(parent),
    )
    .map(|status| status.name())
    .ok_or(SandboxStoreError::Conflict)
}

// formal: blocked — Execute the transaction and exact terminal receipt readback selected by the Runner, decoding whole aggregate equality under majority read concern. | store::workspace_prepare_recovery_mongo_tests::guarded_effects::uncertain_discard_commit_confirms_the_retained_lease_once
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
    let observed = match commit_transaction(&mut tx).await {
        CommitOutcome::Committed => WorkspaceCommitObservation::Committed,
        CommitOutcome::Unknown(error) => WorkspaceCommitObservation::Unknown(error),
        CommitOutcome::Retry(error) => WorkspaceCommitObservation::Retry(error),
        CommitOutcome::Failed(error) => WorkspaceCommitObservation::Failed(error),
    };
    match workspace_commit_action(initialized.id.as_str(), initialized.status, lease, observed) {
        WorkspaceCommitAction::Committed => Ok(initialized),
        WorkspaceCommitAction::ReadBack(lookup, error) => {
            let lease_field = match lookup.field {
                WorkspaceReceiptLeaseField::Discarded => DISCARDED_INITIALIZATION_LEASE,
                WorkspaceReceiptLeaseField::Numbered => "op_lease",
            };
            let mut filter = doc! {
                "_id": lookup.workspace,
                "status": lookup.status.name(),
            };
            filter.insert(format!("{lease_field}.op_id"), lookup.operation);
            filter.insert(
                format!("{lease_field}.op_fence"),
                signed(lookup.fence, "Workspace operation fence")
                    .map_err(SandboxStoreError::Corrupt)?,
            );
            filter.insert(format!("{lease_field}.owner_member"), lookup.member);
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
            workspace_commit_confirmation(current.as_ref() == Some(&initialized), error)
                .map_err(unavailable)?;
            Ok(initialized)
        }
        WorkspaceCommitAction::Unavailable(error) => Err(unavailable(error)),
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

// formal: blocked — Execute the exact admitted rollback fence and paired phase write through Mongo server time, then confirm its matched count or fence miss. | store::workspace_prepare_recovery_mongo_tests::guarded_effects::workspace_expiry_classifies_stale_and_current_fences
pub(in crate::store) async fn fence_expired_effect_outcome(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
) -> Result<TransitionOutcome, SandboxStoreError> {
    let plan =
        workspace_rollback_fence(claimed.status, lease).ok_or(SandboxStoreError::Conflict)?;
    let custody = crate::store::work_claim_authority::workspace_claim(claimed)?;
    let revision =
        signed(claimed.revision, "Workspace claim revision").map_err(SandboxStoreError::Corrupt)?;
    // Server time decides the deadline so a fast worker clock cannot revoke
    // otherwise valid publication.
    let guard = lifecycle_admission_filter(
        claimed.id.as_str(),
        Some(plan.fence),
        plan.status,
        doc! {"$and": [custody, {
            "revision": revision,
            "op_lease.op_id": plan.operation,
            "op_lease.owner_member": plan.member,
            "op_lease.op_kind": plan.kind,
            "op_lease.phase": plan.phase,
            "op_lease.deadline_at_ms": plan.deadline_at_ms,
            "$expr": {"$and": [
                live_workspace_operation_claim(),
                {(plan.deadline_comparison): ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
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
                "op_lease.phase": plan.rollback_phase,
                "workspace_operation_claim.phase": plan.rollback_phase,
            }},
        )
        .write_concern(mongodb::options::WriteConcern::majority())
        .session(&mut session)
        .await
        .map_err(unavailable)?;
    if workspace_rollback_write(changed.matched_count) == WorkspaceRollbackWrite::Applied {
        return Ok(TransitionOutcome::Applied);
    }
    classify_guard_miss(store, &mut session, claimed, lease)
        .await
        .map_err(|error| match error {
            GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
            GuardedWriteError::Mongo(error) => unavailable(error),
        })
}

// formal: blocked — Read the guarded fence miss in the same Mongo session and map its exact observation. | store::workspace_prepare_recovery_mongo_tests::guarded_effects::workspace_expiry_classifies_stale_and_current_fences
pub(in crate::store) async fn classify_guard_miss(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    workspace: &Workspace,
    lease: &ActiveOpLease,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let observed = match check_fence(
        &store.workspaces,
        session,
        workspace.id.as_str(),
        lease.op_fence,
    )
    .await?
    {
        FenceCheck::Current => WorkspaceFenceObservation::Current,
        FenceCheck::StaleFence => WorkspaceFenceObservation::Stale,
        FenceCheck::Superseded => WorkspaceFenceObservation::Superseded,
    };
    Ok(match workspace_fence_miss(observed) {
        WorkspaceFenceMiss::Stale => TransitionOutcome::StaleFence,
        WorkspaceFenceMiss::Superseded => TransitionOutcome::Superseded,
    })
}

// formal: no decision — Borrow the exact parent authority fields from the locked Sandbox record.
fn workspace_publication_parent(parent: &Sandbox) -> WorkspacePublicationParent<'_> {
    WorkspacePublicationParent {
        owner: parent.owner.as_str(),
        status: parent.status,
        credential_generation: parent.credential.key_generation,
        runtime: parent.runtime.as_ref(),
        runtime_high_water: parent.lifecycle.runtime_generation_high_water,
        capturing: parent.lifecycle.checkpoint_capture.is_some(),
        archive_pending: parent.retirement_archive_pending(),
    }
}

// formal: no decision — Borrow immutable publication coordinates from the actual Workspace aggregate.
fn workspace_publication_fields(workspace: &Workspace) -> WorkspacePublicationFields<'_> {
    WorkspacePublicationFields {
        id: workspace.id.as_str(),
        sandbox: workspace.sandbox_id.as_str(),
        owner: workspace.owner.as_str(),
        name: &workspace.name,
        path: &workspace.path,
        revision: workspace.revision,
    }
}

/// Publish the verified Workspace effect while the runtime and operation
/// that supplied it still have custody of this Workspace.
// formal: blocked — Execute the ordinary publication plan under the existing guarded transaction, exact parent and target reads, and terminal row/event writes. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::workspace_transfer_tests::mongo_publication::setup_and_prepared_completion_obey_parent_commit_order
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
    let (from, operation, terminal, mut initialized, failure, requires_live_execution) =
        match effect {
            WorkspaceEffect::Initialized(workspace) => {
                if create_workspace_publication(
                    claimed.status,
                    lease,
                    now,
                    workspace_publication_fields(claimed),
                    parent.id.as_str(),
                    parent.owner.as_str(),
                    CreateWorkspaceEffect::Ready(workspace_publication_fields(&workspace)),
                ) != CreateWorkspacePublication::Ready
                {
                    return Err(domain(SandboxStoreError::Conflict));
                }
                (
                    "preparing",
                    "create_workspace",
                    WorkspaceStatus::Ready,
                    *workspace,
                    None,
                    true,
                )
            }
            WorkspaceEffect::InitializationDiscarded => {
                if create_workspace_publication(
                    claimed.status,
                    lease,
                    now,
                    workspace_publication_fields(claimed),
                    parent.id.as_str(),
                    parent.owner.as_str(),
                    CreateWorkspaceEffect::Discard,
                ) != CreateWorkspacePublication::Discard
                {
                    return Err(domain(SandboxStoreError::Conflict));
                }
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
                    false,
                )
            }
            WorkspaceEffect::Removed
                if claimed.status == WorkspaceStatus::Removing
                    && lease.op_kind == MajorOpKind::RemoveWorkspace =>
            {
                let requires_live_execution = lease.phase != OpExecPhase::FencingRollback;
                (
                    "removing",
                    "remove_workspace",
                    WorkspaceStatus::Removed,
                    claimed.clone(),
                    None,
                    requires_live_execution,
                )
            }
            _ => return Err(domain(SandboxStoreError::Conflict)),
        };
    if terminal == WorkspaceStatus::Removed
        && ((requires_live_execution
            && (lease.phase != OpExecPhase::Executing || now >= lease.deadline_at_ms))
            || claimed.id != initialized.id
            || claimed.sandbox_id != initialized.sandbox_id
            || claimed.owner != initialized.owner
            || claimed.name != initialized.name
            || claimed.path != initialized.path
            || claimed.revision != initialized.revision
            || claimed.sandbox_id != parent.id
            || claimed.owner != parent.owner)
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
    if !workspace_locked_publication_parent_matches(
        workspace_publication_parent(parent),
        workspace_publication_parent(&current),
        current.lifecycle.home == parent.lifecycle.home,
    ) {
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
    let event =
        match workspace_terminal_event(terminal, initialized.resolved_commit.as_ref(), failure) {
            WorkspaceTerminalEvent::Ready(resolved_commit) => SandboxEventKind::WorkspaceReady {
                workspace_id,
                resolved_commit: resolved_commit.clone(),
            },
            WorkspaceTerminalEvent::MissingCommit => {
                return Err(domain(SandboxStoreError::Corrupt(
                    "initialized Workspace commit is missing".into(),
                )))
            }
            WorkspaceTerminalEvent::Failed(failure) => SandboxEventKind::WorkspaceFailed {
                workspace_id,
                failure,
            },
            WorkspaceTerminalEvent::Removed => SandboxEventKind::WorkspaceRemoved { workspace_id },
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
