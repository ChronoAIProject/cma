//! Qualify retained repository and attempt evidence for terminal Workspace failure.
use layer2_core::sandbox::{
    store::{RepositoryPreparationRuntime, SandboxStoreError},
    Sandbox, TypedFailure, Workspace, WorkspaceSource,
};

use super::workspace_settlement_rules::{
    repository_failure_generation, workspace_attempt_pending, workspace_failure_attempt,
    RepositoryPreparation, RepositoryPreparationSource, WorkspaceFailureAttempt,
};

// formal: core — Qualify the actual Workspace preparation and exact bound runtime generation before returning repository failure evidence | workspace_worker::workspace_settlement_rules::repository_failure_generation
pub fn repository_preparation_evidence(
    workspace: &Workspace,
    sandbox: &Sandbox,
    failure_class: &str,
    retryable: bool,
) -> Option<RepositoryPreparationRuntime> {
    let binding = sandbox.runtime.as_ref()?;
    let source = match workspace.source {
        WorkspaceSource::RepositorySnapshot { .. } => {
            RepositoryPreparationSource::RepositorySnapshot
        }
        WorkspaceSource::PublicRepositorySnapshot { .. } => {
            RepositoryPreparationSource::PublicRepositorySnapshot
        }
        WorkspaceSource::GitRepository { .. } => RepositoryPreparationSource::GitRepository,
        WorkspaceSource::Empty => RepositoryPreparationSource::Empty,
    };
    let generation = repository_failure_generation(
        RepositoryPreparation {
            status: workspace.status,
            source,
            resolved_commit: workspace.resolved_commit.as_deref(),
            has_recovery: workspace.work.prepare_recovery.is_some(),
        },
        retryable,
        failure_class,
        binding.provision_generation,
        sandbox.lifecycle.runtime_generation_high_water,
    )?;
    Some(RepositoryPreparationRuntime {
        binding: binding.clone(),
        generation,
        key_generation: sandbox.credential.key_generation,
    })
}

// formal: core — Use the proved last-attempt index and preserve its existing completion or failure before writing. | workspace_worker::workspace_settlement_rules::workspace_failure_attempt
pub fn record_failed_preparation_attempt(
    workspace: &mut Workspace,
    failure: &TypedFailure,
) -> Result<(), SandboxStoreError> {
    let recovery = &mut workspace.work.prepare_recovery;
    let attempts = recovery.as_ref().map(|recovery| recovery.attempts.len());
    let index = match workspace_failure_attempt(workspace.status, attempts) {
        WorkspaceFailureAttempt::NoWitness => return Ok(()),
        WorkspaceFailureAttempt::Conflict => {
            return Err(SandboxStoreError::WorkspaceRecoveryConflict);
        }
        WorkspaceFailureAttempt::InspectLast(index) => index,
    };
    let attempt = recovery
        .as_mut()
        .and_then(|recovery| recovery.attempts.get_mut(index))
        .ok_or(SandboxStoreError::WorkspaceRecoveryConflict)?;
    if !workspace_attempt_pending(attempt.failed.as_ref(), attempt.completion.as_ref()) {
        return Err(SandboxStoreError::WorkspaceRecoveryConflict);
    }
    attempt.failed = Some(failure.clone());
    Ok(())
}
