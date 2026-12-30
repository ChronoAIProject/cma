//! Pin the runtime and removal victims for Workspace effects.

use super::*;
use cma_am_mongo_primitives::guarded::transition_with_fence_where;
use cma_operation_runner::{
    fenced_timeout::rollback_phase,
    workspace::{publication::workspace_parent_identity_matches, target::workspace_runtime_pin},
};
use layer2_core::sandbox::Agent;

pub(in crate::store) fn effect_runtime_target(
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
) -> Result<mongodb::bson::Document, SandboxStoreError> {
    let runtime = parent
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let observed = workspace_runtime_pin(
        runtime.provision_generation,
        parent.lifecycle.runtime_generation_high_water,
        runtime.boot_id.as_deref(),
    )
    .ok_or(SandboxStoreError::SandboxNotReady)?;
    let retained_home = parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(SandboxStoreError::SandboxNotReady)?
        .identity()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(doc! {
        "operation": &lease.op_id,
        "runtime": &runtime.runtime_id,
        "generation": signed(observed.generation, "Workspace effect generation").map_err(SandboxStoreError::Corrupt)?,
        "boot": observed.boot,
        "home": retained_home,
    })
}

pub(in crate::store) async fn pin_effect_target(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    removal_agents: &[Agent],
) -> Result<(), SandboxStoreError> {
    match pin_effect_target_outcome(store, claimed, lease, parent, removal_agents).await? {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::Superseded | TransitionOutcome::StaleFence => {
            Err(SandboxStoreError::Conflict)
        }
    }
}

pub(in crate::store) async fn pin_effect_target_outcome(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &layer2_core::sandbox::Sandbox,
    removal_agents: &[Agent],
) -> Result<TransitionOutcome, SandboxStoreError> {
    use crate::store::transaction_terminal::GuardedTerminal as _;
    use layer2_core::sandbox::store::WorkAuthority;

    WorkAuthority::current()?;
    if !workspace_parent_identity_matches(
        claimed.sandbox_id.as_str(),
        claimed.owner.as_str(),
        parent.id.as_str(),
        parent.owner.as_str(),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let (status, kind) = match (claimed.status, lease.op_kind) {
        (WorkspaceStatus::Preparing, MajorOpKind::CreateWorkspace) => {
            ("preparing", "create_workspace")
        }
        (WorkspaceStatus::Removing, MajorOpKind::RemoveWorkspace) => {
            ("removing", "remove_workspace")
        }
        _ => return Err(SandboxStoreError::Conflict),
    };
    let target = effect_runtime_target(lease, parent)?;
    let custody = crate::store::work_claim_authority::workspace_claim(claimed)?;
    let phase = mongodb::bson::serialize_to_bson(&lease.phase)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let parent_status =
        crate::store::work_publication::workspace::effect_parent_status(claimed, parent)?;
    let parent_filter = crate::store::work_publication::parent(
        doc! {
            "_id": parent.id.as_str(),
            "owner": parent.owner.as_str(),
            "status": parent_status,
            "revision": signed(parent.revision, "Workspace effect parent revision").map_err(SandboxStoreError::Corrupt)?,
        },
        parent.id.as_str(),
    )?;
    let target_condition = if !rollback_phase(lease.phase) {
        doc! {"$or": [
            {
                "workspace_effect_target": {"$exists": false},
                "$expr": {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            },
            {"workspace_effect_target": &target},
        ]}
    } else {
        doc! {"workspace_effect_target": &target}
    };
    let claim_filter = doc! {
        "revision": signed(claimed.revision, "Workspace claim revision").map_err(SandboxStoreError::Corrupt)?,
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_kind": kind,
        "op_lease.phase": phase,
        "op_lease.owner_member": &lease.owner_member,
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
        "workspace_operation_claim.originating_fence": signed(lease.originating_fence(), "Workspace originating fence").map_err(SandboxStoreError::Corrupt)?,
        "$expr": live_workspace_operation_claim(),
    };
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut tx = store.client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut tx).await.map_err(unavailable)?;
    let locked = store
        .sandboxes
        .find_one_and_update(
            parent_filter,
            doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
        )
        .session(&mut tx)
        .await
        .map_err(unavailable)?;
    let Some(locked) = locked else {
        let _ = tx.abort_guarded().await;
        return Err(SandboxStoreError::Conflict);
    };
    let current = crate::store::sandboxes::read_sandbox(&locked)?;
    if crate::store::work_publication::workspace::effect_parent_status(claimed, &current)?
        != parent_status
        || current.credential.key_generation != parent.credential.key_generation
        || current.operation_lease() != parent.operation_lease()
        || effect_runtime_target(lease, &current)? != target
    {
        let _ = tx.abort_guarded().await;
        return Err(SandboxStoreError::Conflict);
    }
    let mut filters = vec![custody, target_condition, claim_filter];
    if lease.op_kind == MajorOpKind::RemoveWorkspace {
        let children = read_removal_children(store, claimed, &mut tx)
            .await
            .map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
            })?;
        let mut observed: Vec<_> = removal_agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect();
        observed.sort_unstable();
        let mut current: Vec<_> = children
            .agents
            .iter()
            .map(|agent| agent.id.as_str())
            .collect();
        current.sort_unstable();
        if observed != current || !children.is_terminal() {
            let _ = tx.abort_guarded().await;
            return Err(SandboxStoreError::Conflict);
        }
        children
            .lock(store, claimed, &mut tx)
            .await
            .map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
            })?;
        filters.push(doc! {"workspace_removal_victims": children.identities()});
    }
    let outcome = transition_with_fence_where(
        &store.workspaces,
        &mut tx,
        claimed.id.as_str(),
        lease.op_fence,
        status,
        doc! {"$and": filters},
        doc! {"$set": {"workspace_effect_target": target}},
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
        GuardedWriteError::Mongo(error) => unavailable(error),
    })?;
    if outcome != TransitionOutcome::Applied {
        let _ = tx.abort_guarded().await;
        return Ok(outcome);
    }
    match commit_transaction(&mut tx).await {
        CommitOutcome::Committed => Ok(outcome),
        CommitOutcome::Retry(error)
        | CommitOutcome::Unknown(error)
        | CommitOutcome::Failed(error) => Err(unavailable(error)),
    }
}
