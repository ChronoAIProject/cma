//! Single-snapshot admission evidence for a previously prepared Workspace.

use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    runtime_binding::RuntimeBinding,
    status::{SandboxStatus, WorkspaceStatus},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_prepared_admission_spec.rs");

// Rule — A failed snapshot read preserves its exact error. A missing row has no comparison. A found row advances only when comparing its exact aggregate with the claimed snapshot succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires prepared_snapshot_comparison_bound(observed, expected, same),
    ensures prepared_snapshot_matches_result(observed, expected, same, result),
))]
pub fn prepared_snapshot_matches<T, E>(
    observed: Result<Option<T>, E>,
    expected: T,
    same: impl FnOnce(T, T) -> bool,
) -> Result<bool, E> {
    match observed {
        Err(error) => Err(error),
        Ok(None) => Ok(false),
        Ok(Some(actual)) => Ok(same(actual, expected)),
    }
}

// Rule — Proof validation fails before ownership is consulted. Missing ownership preserves its own error, and missing setup is an ordinary fallback only after valid proof and ownership; otherwise carry the exact ownership and setup receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_completion_opening_result(validation, ownership, setup, result)))]
pub fn prepared_completion_opening<O, S, E>(
    validation: Result<(), E>,
    ownership: Result<O, E>,
    setup: Option<S>,
) -> Result<Option<(O, S)>, E> {
    validation?;
    let ownership = ownership?;
    Ok(match setup {
        Some(setup) => Some((ownership, setup)),
        None => None,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedExecutionFields {
    pub depth: u32,
    pub command_seconds: u64,
    pub total_seconds: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedAdmittedWorkspace<'a> {
    pub profile_slot: Option<u16>,
    pub owner: &'a str,
    pub parent: &'a str,
    pub workspace: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub empty: bool,
    pub execution: Option<PreparedExecutionFields>,
    pub status: WorkspaceStatus,
    pub has_work_lease: bool,
    pub resolved_commit: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedAdmittedParent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub lifecycle_operation: Option<&'a str>,
    pub runtime: Option<&'a RuntimeBinding>,
    pub delivered: bool,
    pub capturing: bool,
    pub status: SandboxStatus,
    pub operation_lease: Option<&'a ActiveOpLease>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparedReceiptAdmission<'a> {
    pub owner: &'a str,
    pub lifecycle_operation: &'a str,
    pub runtime: Option<&'a RuntimeBinding>,
    pub workspace: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub execution: PreparedExecutionFields,
    pub commit: &'a str,
}

// Rule — A prepared completion needs the exact owned parent, retained Runtime process, first Workspace, execution limits, optional prior commit and active executing ClaimPreparedSandbox operation. Bind time never changes prepared Runtime identity.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures prepared_receipt_admission_result(parent, workspace, proof, allowed)))]
pub fn prepared_receipt_admission(
    parent: PreparedAdmittedParent<'_>,
    workspace: PreparedAdmittedWorkspace<'_>,
    proof: PreparedReceiptAdmission<'_>,
) -> bool {
    let lifecycle = match parent.lifecycle_operation {
        Some(operation) => operation == proof.lifecycle_operation,
        None => false,
    };
    let runtime = match (parent.runtime, proof.runtime) {
        (Some(current), Some(expected)) => {
            let boot = match (current.boot_id.as_ref(), expected.boot_id.as_ref()) {
                (None, None) => true,
                (Some(current), Some(expected)) => current.as_str() == expected.as_str(),
                _ => false,
            };
            current.same_environment(expected) && boot
        }
        _ => false,
    };
    let execution = match workspace.execution {
        Some(actual) => {
            actual.depth == proof.execution.depth
                && actual.command_seconds == proof.execution.command_seconds
                && actual.total_seconds == proof.execution.total_seconds
        }
        None => false,
    };
    let source_commit = match workspace.resolved_commit {
        Some(commit) => commit == proof.commit,
        None => true,
    };
    let mut claim_operation = "create:".to_owned();
    claim_operation.push_str(parent.sandbox);
    let operation = match parent.operation_lease {
        Some(lease) => {
            let lease = lease.observe();
            matches!(lease.kind, MajorOpKind::ClaimPreparedSandbox)
                && matches!(lease.phase, OpExecPhase::Executing)
                && lease.id == claim_operation.as_str()
        }
        None => false,
    };
    lifecycle
        && parent.owner == proof.owner
        && runtime
        && workspace.profile_slot == Some(0)
        && workspace.owner == proof.owner
        && workspace.parent == parent.sandbox
        && workspace.workspace == proof.workspace
        && workspace.name == proof.name
        && workspace.path == proof.path
        && workspace.empty
        && execution
        && matches!(workspace.status, WorkspaceStatus::Preparing)
        && workspace.has_work_lease
        && source_commit
        && parent.delivered
        && matches!(
            parent.status,
            SandboxStatus::Provisioning | SandboxStatus::Active
        )
        && operation
        && !parent.capturing
}
