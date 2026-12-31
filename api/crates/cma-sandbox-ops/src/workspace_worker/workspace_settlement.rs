//! Qualify retained repository and attempt evidence for terminal Workspace failure.
use layer2_core::sandbox::{
    store::{RepositoryPreparationRuntime, SandboxStoreError},
    Sandbox, TypedFailure, Workspace, WorkspaceSource, WorkspaceStatus,
};

use super::workspace_settlement_rules::{
    repository_failure_generation, workspace_failure_attempt, WorkspaceFailureAttempt,
};

// formal: blocked — Carry the exact bound runtime and key generation into terminal repository preparation settlement. | layer2-core Workspace, Sandbox, RuntimeBinding and RepositoryPreparationRuntime | repository_failure_generation proves eligibility and the admitted generation. | workspace_settlement::terminal_repository_evidence_requires_the_current_initial_runtime
pub fn repository_preparation_evidence(
    workspace: &Workspace,
    sandbox: &Sandbox,
    failure_class: &str,
    retryable: bool,
) -> Option<RepositoryPreparationRuntime> {
    let binding = sandbox.runtime.as_ref()?;
    let generation = repository_failure_generation(
        workspace.is_initial_preparation(),
        matches!(
            workspace.source,
            WorkspaceSource::RepositorySnapshot { .. }
                | WorkspaceSource::PublicRepositorySnapshot { .. }
        ),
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

// formal: blocked — Store failure evidence only on the exact pending recovery attempt. | layer2-core WorkspacePrepareRecoveryAttempt Vec and TypedFailure | workspace_failure_attempt selects whether to update, refuse or leave the attempt alone. | workspace_settlement::only_a_pending_preparation_attempt_records_terminal_failure
pub fn record_failed_preparation_attempt(
    workspace: &mut Workspace,
    failure: &TypedFailure,
) -> Result<(), SandboxStoreError> {
    let recovering = workspace.work.prepare_recovery.is_some();
    let attempt = workspace
        .work
        .prepare_recovery
        .as_mut()
        .and_then(|recovery| recovery.attempts.last_mut());
    let recorded = attempt
        .as_ref()
        .map(|attempt| (attempt.failed.is_some(), attempt.completion.is_some()));
    match workspace_failure_attempt(
        workspace.status == WorkspaceStatus::Preparing,
        recovering,
        recorded,
    ) {
        WorkspaceFailureAttempt::NoWitness => Ok(()),
        WorkspaceFailureAttempt::Conflict => Err(SandboxStoreError::WorkspaceRecoveryConflict),
        WorkspaceFailureAttempt::RecordFailure => {
            let attempt = attempt.ok_or(SandboxStoreError::WorkspaceRecoveryConflict)?;
            attempt.failed = Some(failure.clone());
            Ok(())
        }
    }
}
