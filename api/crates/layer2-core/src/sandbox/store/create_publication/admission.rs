//! The original numbered custody of a claimed Prepared Sandbox.

use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};

use super::SandboxStoreError;
use crate::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    Sandbox,
};

/// Create the initial Prepared context from the stored parent and its Claim.
// formal: core — Project the bound runtime and retained native Claim. Keep the chosen generation and fence in the numbered allocation context. | create_publication_rules::prepared_create_custody, lease::ActiveOpLease::successor
pub fn initial_prepared_create_context(
    sandbox: &Sandbox,
    member: String,
    warm_receiver_fence: Option<u64>,
    admitted_at_ms: i64,
) -> Result<OperationContext, SandboxStoreError> {
    let claim = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.retained_native_claim())
        .ok_or(SandboxStoreError::Conflict)?;
    let (runtime_generation, fence) =
        super::super::create_publication_rules::prepared_create_custody(
            sandbox
                .runtime
                .as_ref()
                .and_then(|binding| binding.provision_generation),
            claim.request.runtime_generation,
            warm_receiver_fence,
        )
        .ok_or(SandboxStoreError::Conflict)?;
    let mut lease = ActiveOpLease::successor(
        None,
        format!("create:{}", sandbox.id),
        MajorOpKind::ClaimPreparedSandbox,
        member,
        admitted_at_ms,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    lease.op_fence = fence;

    Ok(OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: crate::DeterministicKeyTree::runtime_allocation_name(
                sandbox.id.as_str(),
            ),
            claim: Some(ProviderObjectVersion {
                uid: claim.uid.clone(),
                resource_version: claim.resource_version.clone(),
            }),
            controller: None,
        },
    })
}

/// Keep the Prepared Workspace's original predecessor number across takeover.
// formal: core — Pass the original, never the current, parent fence to the child rule. | create_publication_rules::prepared_child_fence
pub fn prepared_workspace_predecessor(ctx: &OperationContext) -> u64 {
    super::super::create_publication_rules::prepared_child_fence(ctx.lease.originating_fence())
}

/// The branch retained when a native preparation becomes the owned Worktree.
// formal: no decision — Derive the existing open operation key under the original preparation coordinates.
pub fn prepared_worktree_branch(sandbox: &str) -> String {
    let operation =
        crate::DeterministicKeyTree::new(sandbox, &format!("native-preparation:{sandbox}"), 1)
            .supervisor_operation_key("open_agent_complete");
    format!("cma/wt-1-{operation}")
}
