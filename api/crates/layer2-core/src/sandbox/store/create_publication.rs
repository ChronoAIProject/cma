//! Sandbox Create parent transitions shared by the storage implementations.

mod admission;
pub use admission::{
    initial_prepared_create_context, prepared_workspace_predecessor, prepared_worktree_branch,
};

use cma_operation_runner::fenced_timeout::{OperationContext, RollbackCause};

use super::create_publication_rules::{create_failure_description, create_success_revision};
use super::SandboxStoreError;
use crate::sandbox::{Sandbox, SandboxCredentialAuthority, SandboxStatus, TypedFailure};

/// Construct the successful Create successor. The writer still checks current
/// custody and commits the parent, child rows and event atomically.
// formal: core — Project the actual parent, phase and generation; publish the selected revision and settle the existing work schedule. | create_publication_rules::create_success_revision
pub fn prepare_create_success(
    ctx: &OperationContext,
    parent: &Sandbox,
    credential: &SandboxCredentialAuthority,
    at: &str,
) -> Result<Sandbox, SandboxStoreError> {
    let revision = create_success_revision(
        parent.id.as_str(),
        ctx.sandbox_id.as_str(),
        parent.status,
        ctx.lease.phase,
        credential.generation,
        parent.revision,
    )
    .ok_or(SandboxStoreError::Conflict)?;

    let mut active = parent.clone();
    active.credential.current = Some(credential.clone());
    active.credential.delivered = true;
    active.credential.key_generation = 1;
    active.work.settle(at.to_owned());
    active.status = SandboxStatus::Active;
    active.revision = revision;
    active.updated_at = at.to_owned();
    active.failure = None;
    active
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(active)
}

/// Construct the failed Create successor after the writer has bound the
/// rollback Home. Return the same failure for the child rows and terminal event.
// formal: core — Build the existing Failed transition with the diagnostic selected for the actual cause. | create_publication_rules::create_failure_description
pub fn prepare_create_failure(
    mut failed: Sandbox,
    cause: RollbackCause,
    at: &str,
) -> Result<(Sandbox, TypedFailure), SandboxStoreError> {
    failed.runtime = None;
    failed.work.settle(at.to_owned());
    let (class, detail) = create_failure_description(cause);
    let failure = TypedFailure {
        class: class.into(),
        detail: detail.into(),
    };
    failed
        .transition(SandboxStatus::Failed, at.to_owned(), Some(failure.clone()))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    failed
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok((failed, failure))
}

#[cfg(test)]
mod tests;
