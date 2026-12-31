//! Build the exact numbered Workspace effect target and storage guards.

use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::SandboxStoreError,
    Sandbox, Workspace,
};
use mongodb::bson::{doc, Document};

use crate::{
    sandbox_storage::signed, work_claim_authority::workspace_claim,
    workspace_numbered_renewal::live_workspace_operation_claim,
};

pub mod rules;
use rules::{
    effect_generation, effect_kind, effect_parent_matches, effect_pin_window, EffectOperation,
    EffectPinWindow,
};

// formal: core — Pin the original operation, current runtime generation, boot and home. | BSON and Sandbox aggregate | Preserve the nonzero generation check, required boot and exact retained home identity. Also decided by cma_kit_mongo::integer::signed_value. | workspace_effect_target::rules::effect_generation
pub fn effect_runtime_target(
    lease: &ActiveOpLease,
    parent: &Sandbox,
) -> Result<Document, SandboxStoreError> {
    let runtime = parent
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let generation = effect_generation(
        runtime.provision_generation,
        parent.lifecycle.runtime_generation_high_water,
    )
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

// formal: core — Build the original effect guard for the same parent and exact claim. | BSON and domain aggregates | Enforce the parent pair, supported lifecycle and phase's original pin gate before the caller's transaction. Also decided by workspace_effect_target::rules::effect_kind, workspace_effect_target::rules::effect_pin_window. | workspace_effect_target::rules::effect_parent_matches
pub fn prepare_workspace_effect(
    claimed: &Workspace,
    lease: &ActiveOpLease,
    parent: &Sandbox,
    qualify_parent_status: fn(&Workspace, &Sandbox) -> Result<&'static str, SandboxStoreError>,
    qualify_parent_filter: fn(Document, &str) -> Result<Document, SandboxStoreError>,
) -> Result<WorkspaceEffectTarget, SandboxStoreError> {
    if !effect_parent_matches(
        claimed.sandbox_id.as_str(),
        parent.id.as_str(),
        claimed.owner.as_str(),
        parent.owner.as_str(),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let operation = match lease.op_kind {
        MajorOpKind::CreateWorkspace => EffectOperation::Create,
        MajorOpKind::RemoveWorkspace => EffectOperation::Remove,
        _ => EffectOperation::Other,
    };
    let (status, kind) =
        effect_kind(claimed.status.name(), operation).ok_or(SandboxStoreError::Conflict)?;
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
    let target_condition = effect_pin_filter(&target, lease.phase == OpExecPhase::Executing);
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

// formal: core — Allow a first pin only in Executing before the MongoDB deadline. | BSON Document | Other phases require the exact existing target. | workspace_effect_target::rules::effect_pin_window
pub fn effect_pin_filter(target: &Document, executing: bool) -> Document {
    match effect_pin_window(executing) {
        EffectPinWindow::BeforeDeadlineOrAlreadyPinned => doc! {"$or": [
            {
                "workspace_effect_target": {"$exists": false},
                "$expr": {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            },
            {"workspace_effect_target": target},
        ]},
        EffectPinWindow::AlreadyPinned => doc! {"workspace_effect_target": target},
    }
}
