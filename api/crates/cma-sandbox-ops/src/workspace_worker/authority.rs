//! Qualify the durable authority carried by a Workspace mutation.

use std::time::{Duration, SystemTime};

use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus, Workspace};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};

use super::authority_rules::{
    workspace_claimed_fence, workspace_effect_deadline, workspace_parent_allows,
    workspace_runtime_identity, WorkspaceParent,
};

// formal: blocked — Derive the remaining wall-clock budget under the executing lease. | std::time::SystemTime and Duration | workspace_effect_deadline proves phase and conversion before the wall-clock calculation. | worker_custody::workspace_effect_budget_uses_the_operation_deadline
pub fn workspace_effect_budget(lease: &ActiveOpLease) -> Result<Duration, SandboxStoreError> {
    let deadline_ms =
        workspace_effect_deadline(lease.phase == OpExecPhase::Executing, lease.deadline_at_ms)
            .ok_or(SandboxStoreError::Conflict)?;
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_millis(deadline_ms))
        .ok_or(SandboxStoreError::Conflict)?
        .duration_since(SystemTime::now())
        .map_err(|_| SandboxStoreError::Conflict)
}

// formal: blocked — Read the current Workspace work lease. | legacy Workspace and String projection | workspace_claimed_fence binds the holder and returned fence. | worker_custody::workspace_claimed_fence_rule
pub fn claimed_fence(workspace: &Workspace, holder: &str) -> Result<u64, SandboxStoreError> {
    workspace_claimed_fence(
        workspace
            .work
            .lease
            .as_ref()
            .map(|lease| (lease.holder.as_str(), lease.fence)),
        holder,
    )
    .ok_or(SandboxStoreError::Conflict)
}

// formal: blocked — Construct exact provenance for the admitted Workspace parent. | legacy Workspace, Sandbox, HomeAttachment::identity and wire MutationProvenance | The parent admission and current boot/generation selections are proved before constructing the provider request. | worker_custody::workspace_provenance_binds_the_retained_parent
pub fn workspace_mutation_provenance(
    workspace: &Workspace,
    parent: &Sandbox,
    originating_fence: u64,
) -> Result<MutationProvenance, SandboxStoreError> {
    if !workspace_parent_allows(
        WorkspaceParent {
            sandbox_id: parent.id.as_str(),
            owner: parent.owner.as_str(),
            active: parent.status == SandboxStatus::Active,
            profile_bootstrap_ready: workspace.profile_bootstrap_is_ready(parent),
            credential_delivered: parent.credential.delivered,
            capturing_checkpoint: parent.lifecycle.checkpoint_capture.is_some(),
            retirement_pending: parent.retirement_archive_pending(),
        },
        workspace.sandbox_id.as_str(),
        workspace.owner.as_str(),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let runtime = parent
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let (generation, boot_id) = workspace_runtime_identity(
        runtime.provision_generation,
        parent.lifecycle.runtime_generation_high_water,
        runtime.boot_id.as_deref(),
    )
    .ok_or(SandboxStoreError::SandboxNotReady)?;
    let home_identity = parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(SandboxStoreError::SandboxNotReady)?
        .identity()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(MutationProvenance {
        originating_fence,
        runtime: RuntimeIdentity {
            sandbox_id: parent.id.to_string(),
            generation,
            home_identity,
            boot_id: boot_id.to_owned(),
        },
        workspace_id: None,
    })
}
