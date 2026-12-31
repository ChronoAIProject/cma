//! Qualify the durable authority carried by a Workspace mutation.

use std::time::{Duration, SystemTime};

use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, Workspace};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};

use super::authority_rules::{
    workspace_claimed_fence, workspace_effect_deadline, workspace_mutation_plan,
    workspace_remaining_budget, WorkspaceHome, WorkspaceMutationPlan, WorkspaceParent,
};

// formal: blocked — Derive the remaining wall-clock budget under the executing lease. | std::time::SystemTime and Duration | workspace_effect_deadline and workspace_remaining_budget prove phase, deadline and exact remaining nanoseconds around the clock sample. | worker_custody::workspace_effect_budget_uses_the_operation_deadline
pub fn workspace_effect_budget(lease: &ActiveOpLease) -> Result<Duration, SandboxStoreError> {
    let deadline_ms = workspace_effect_deadline(lease.phase, lease.deadline_at_ms)
        .ok_or(SandboxStoreError::Conflict)?;
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_millis(deadline_ms))
        .ok_or(SandboxStoreError::Conflict)?;
    let observed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .map_err(|before| before.duration().as_nanos());
    let (seconds, nanos) =
        workspace_remaining_budget(deadline_ms, observed).ok_or(SandboxStoreError::Conflict)?;
    Ok(Duration::new(seconds, nanos))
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

// formal: blocked — Construct exact provenance for the admitted Workspace parent. | provider HomeVolumeAttachment::identity | workspace_mutation_plan proves the complete admission and carries the exact runtime, Home and fence into the existing codec. | worker_custody::workspace_provenance_binds_the_retained_parent
pub fn workspace_mutation_provenance(
    workspace: &Workspace,
    parent: &Sandbox,
    originating_fence: u64,
) -> Result<MutationProvenance, SandboxStoreError> {
    let route = workspace_mutation_plan(
        WorkspaceParent {
            bootstrap: parent.workspace_bootstrap_parent(),
            capturing_checkpoint: parent.lifecycle.checkpoint_capture.is_some(),
            archive_verified: parent
                .lifecycle
                .retirement_archive
                .as_ref()
                .map(|gate| gate.verified.is_some()),
        },
        workspace.workspace_bootstrap_child(),
        parent
            .runtime
            .as_ref()
            .map(|runtime| (runtime.provision_generation, runtime.boot_id.as_deref())),
        parent.lifecycle.runtime_generation_high_water,
        parent.lifecycle.home.as_ref().map(|home| WorkspaceHome {
            request: &home.request,
            receipt: home.receipt.as_ref(),
            released: home.released,
        }),
        originating_fence,
    );
    match route {
        WorkspaceMutationPlan::Conflict => Err(SandboxStoreError::Conflict),
        WorkspaceMutationPlan::NotReady => Err(SandboxStoreError::SandboxNotReady),
        WorkspaceMutationPlan::Authorized {
            originating_fence,
            sandbox_id,
            generation,
            boot_id,
            request,
            receipt,
        } => {
            let home_identity = layer3_adapter::HomeVolumeAttachment {
                request: request.clone(),
                receipt: receipt.clone(),
            }
            .identity()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Ok(MutationProvenance {
                originating_fence,
                runtime: RuntimeIdentity {
                    sandbox_id: sandbox_id.to_owned(),
                    generation,
                    home_identity,
                    boot_id: boot_id.to_owned(),
                },
                workspace_id: None,
            })
        }
    }
}
