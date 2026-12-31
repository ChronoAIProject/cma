//! Build the exact numbered Workspace effect target and storage guards.

use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::SandboxStoreError,
    Sandbox, Workspace, WorkspaceStatus,
};
use mongodb::bson::{doc, Document};

use crate::{
    sandbox_storage::signed, work_claim_authority::workspace_claim,
    workspace_numbered_renewal::live_workspace_operation_claim,
};

pub fn effect_runtime_target(
    lease: &ActiveOpLease,
    parent: &Sandbox,
) -> Result<Document, SandboxStoreError> {
    let runtime = parent
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let generation = runtime
        .provision_generation
        .filter(|value| *value != 0 && *value == parent.lifecycle.runtime_generation_high_water)
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let boot = runtime
        .boot_id
        .as_deref()
        .filter(|id| !id.is_empty())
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
        "generation": signed(generation, "Workspace effect generation").map_err(SandboxStoreError::Corrupt)?,
        "boot": boot,
        "home": retained_home,
    })
}

pub struct WorkspaceEffectTarget {
    pub target: Document,
    pub parent_status: &'static str,
    pub parent_filter: Document,
    pub status: &'static str,
    pub filters: Vec<Document>,
}

pub fn prepare_workspace_effect(
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &Sandbox,
    qualify_parent_status: fn(&Workspace, &Sandbox) -> Result<&'static str, SandboxStoreError>,
    qualify_parent_filter: fn(Document, &str) -> Result<Document, SandboxStoreError>,
) -> Result<WorkspaceEffectTarget, SandboxStoreError> {
    if claimed.sandbox_id != parent.id || claimed.owner != parent.owner {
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
    let custody = workspace_claim(claimed)?;
    let phase = mongodb::bson::serialize_to_bson(&lease.phase)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let parent_status = qualify_parent_status(claimed, parent)?;
    let parent_filter = qualify_parent_filter(
        doc! {
            "_id": parent.id.as_str(),
            "owner": parent.owner.as_str(),
            "status": parent_status,
            "revision": signed(parent.revision, "Workspace effect parent revision").map_err(SandboxStoreError::Corrupt)?,
        },
        parent.id.as_str(),
    )?;
    let target_condition = if lease.phase == OpExecPhase::Executing {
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
    Ok(WorkspaceEffectTarget {
        target,
        parent_status,
        parent_filter,
        status,
        filters: vec![custody, target_condition, claim_filter],
    })
}
