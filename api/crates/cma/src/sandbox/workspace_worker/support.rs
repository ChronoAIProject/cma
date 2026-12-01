use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus, TypedFailure, Workspace};
use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};
use layer3_adapter::{
    AdapterError, SetupReceipt, WorkspaceReceipt, WorkspaceRequest, WorkspaceSetupRequest,
};
use std::time::{Duration, SystemTime};

pub(super) fn workspace_effect_budget(
    lease: &ActiveOpLease,
) -> Result<Duration, SandboxStoreError> {
    if lease.phase != OpExecPhase::Executing {
        return Err(SandboxStoreError::Conflict);
    }
    let deadline_ms =
        u64::try_from(lease.deadline_at_ms).map_err(|_| SandboxStoreError::Conflict)?;
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_millis(deadline_ms))
        .ok_or(SandboxStoreError::Conflict)?
        .duration_since(SystemTime::now())
        .map_err(|_| SandboxStoreError::Conflict)
}

pub(super) fn claimed_fence(workspace: &Workspace, holder: &str) -> Result<u64, SandboxStoreError> {
    workspace
        .work
        .lease
        .as_ref()
        .filter(|lease| lease.holder == holder)
        .map(|lease| lease.fence)
        .ok_or(SandboxStoreError::Conflict)
}

pub(super) fn workspace_mutation_provenance(
    workspace: &Workspace,
    parent: &Sandbox,
    originating_fence: u64,
) -> Result<MutationProvenance, SandboxStoreError> {
    let profile_bootstrap = workspace.status == layer2_core::sandbox::WorkspaceStatus::Preparing
        && parent.status == SandboxStatus::Installing
        && matches!(
            workspace.origin,
            layer2_core::sandbox::WorkspaceOrigin::SandboxProfile { .. }
        )
        && workspace.origin_matches_sandbox_profile(parent);
    if parent.id != workspace.sandbox_id
        || parent.owner != workspace.owner
        || (parent.status != SandboxStatus::Active && !profile_bootstrap)
        || !parent.credential.delivered
        || parent.lifecycle.checkpoint_capture.is_some()
        || parent.retirement_archive_pending()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let runtime = parent
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let generation = runtime
        .provision_generation
        .filter(|generation| {
            *generation != 0 && *generation == parent.lifecycle.runtime_generation_high_water
        })
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    let boot_id = runtime
        .boot_id
        .clone()
        .filter(|boot| !boot.is_empty())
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
            boot_id,
        },
        workspace_id: None,
    })
}

pub(super) fn valid_commit(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64) && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn valid_prepare_receipt(
    request: &WorkspaceRequest,
    receipt: &WorkspaceReceipt,
    expected_path: &str,
) -> bool {
    receipt.operation_id == request.operation_id
        && receipt.request_sha256 == request.request_sha256
        && receipt.workspace_id == request.workspace_id
        && receipt.name == request.name
        && receipt.path == expected_path
        && valid_commit(&receipt.resolved_commit)
        && match &request.source {
            layer3_adapter::WorkspaceSource::RepositorySnapshot { reference, .. } => {
                receipt.source_commit.as_deref().is_some_and(valid_commit)
                    && (request.repository_connection_id.is_none()
                        || &receipt.source_commit == reference)
            }
            layer3_adapter::WorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
                receipt.source_commit.as_ref() == Some(commit)
            }
            _ => receipt.source_commit.is_none(),
        }
}

pub(super) fn valid_setup_receipt(request: &WorkspaceSetupRequest, receipt: &SetupReceipt) -> bool {
    receipt.operation_id == request.operation_id
        && receipt.request_sha256 == request.request_sha256
        && receipt.workspace_id == request.workspace_id
        && receipt.commands.len() == request.commands.len()
        && receipt.commands.iter().enumerate().all(|(index, command)| {
            command.index == index as u32
                && command.exit_code == 0
                && valid_sha256(&command.stdout_sha256)
                && valid_sha256(&command.stderr_sha256)
        })
}

pub(super) fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Debug)]
pub(super) struct WorkerFailure {
    pub(super) observation: Option<layer3_adapter::workspace_prepare_observation::Observation>,
    pub(super) class: &'static str,
    pub(super) detail: &'static str,
    pub(super) retryable: bool,
}

impl WorkerFailure {
    pub(super) fn retryable(detail: &'static str) -> Self {
        Self {
            observation: None,
            class: "workspace_dependency_unavailable",
            detail,
            retryable: true,
        }
    }

    pub(super) fn terminal(class: &'static str, detail: &'static str) -> Self {
        Self {
            observation: None,
            class,
            detail,
            retryable: false,
        }
    }

    pub(super) fn invalid_receipt() -> Self {
        Self::terminal(
            "workspace_runtime_receipt_invalid",
            "runtime returned invalid workspace evidence",
        )
    }

    pub(super) fn typed(&self) -> TypedFailure {
        TypedFailure {
            class: self.class.into(),
            detail: self.detail.into(),
        }
    }
}

pub(super) fn failure(error: AdapterError) -> WorkerFailure {
    match error {
        AdapterError::StaleFence { .. } => {
            WorkerFailure::retryable("Workspace runtime authority changed")
        }
        AdapterError::AccessRevoked => WorkerFailure::terminal(
            "workspace_access_revoked",
            "current runtime authority was revoked",
        ),
        AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::PromptNotWritten(_)
        | AdapterError::NativePoolDefinitionAbsent { .. }
        | AdapterError::NativeClaimNotReady(_)
        | AdapterError::RuntimeStartupHold(_)
        | AdapterError::Unavailable(_) => {
            WorkerFailure::retryable("workspace runtime is temporarily unavailable")
        }
        AdapterError::InitializeWorkspaceDiscarded(_) => {
            WorkerFailure::retryable("Workspace cleanup proof was not matched")
        }
        AdapterError::RuntimeLedgerHold(_) => {
            WorkerFailure::retryable("runtime mutation ledger capacity requires recovery")
        }
        AdapterError::RuntimeCapacity(_) => WorkerFailure::retryable("runtime_request_capacity_exhausted; admitted operation retained"),
        AdapterError::AtCapacity(_) => WorkerFailure::terminal(
            "workspace_resource_quota",
            "workspace runtime has no available capacity",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_ref_not_found:") => WorkerFailure::terminal(
            "repository_ref_not_found", "The requested repository ref could not be found. Start another task to change the ref.",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_unavailable:") => WorkerFailure::terminal(
            "repository_unavailable", "The repository is unavailable to the connected account. Check repository access before starting another task.",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_archive_unavailable:") => WorkerFailure::terminal(
            "repository_archive_unavailable", "The repository archive is unavailable. Check access to the requested revision before starting another task.",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_connection_required:") => WorkerFailure::terminal(
            "repository_connection_required", "GitHub authorization does not allow repository preparation. Check the existing GitHub connection before starting another task.",
        ),
        AdapterError::Rejected(detail) if detail.starts_with("repository_source_invalid:") => WorkerFailure::terminal(
            "repository_source_invalid", "Repository files could not be safely prepared. The task has not run. Check source contents before starting another task.",
        ),
        AdapterError::Rejected(_)
        | AdapterError::AdmittedSandboxSpecDrift
        | AdapterError::NativePoolBindingUidMismatch
        | AdapterError::NativePoolTargetWatermarkDrift
        | AdapterError::NativePoolTargetSuperseded
        | AdapterError::NativePoolDrainUnrecordedClaim
        | AdapterError::NativePoolDrainAttachedMember
        | AdapterError::NativePoolConfigurationDrift
        | AdapterError::DesktopStarting
        | AdapterError::DesktopFailed
        | AdapterError::SkillUpgradeRefused(_)
        | AdapterError::OperationIdentityConflict(_)
        | AdapterError::Unsupported(_) => WorkerFailure::terminal(
            "workspace_runtime_rejected",
            "workspace runtime rejected the operation",
        ),
        AdapterError::RuntimeContractMismatch(_) => WorkerFailure::terminal(
            "workspace_runtime_contract_mismatch",
            "workspace runtime contract was not admitted",
        ),
    }
}

#[cfg(test)]
mod tests {
    use layer3_adapter::{CommandReceipt, WorkspaceSource};

    use super::*;

    fn sha() -> String {
        "a".repeat(64)
    }

    #[test]
    fn prepare_receipts_bind_the_entire_request_identity() {
        let request = WorkspaceRequest::new(
            "workspace:wks-one:prepare:v1",
            "wks-one",
            "project",
            WorkspaceSource::Init,
        );
        let mut receipt = WorkspaceReceipt {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            workspace_id: request.workspace_id.clone(),
            name: request.name.clone(),
            path: "/home/cma/project".into(),
            resolved_commit: "a".repeat(40),
            source_commit: None,
        };
        assert!(valid_prepare_receipt(
            &request,
            &receipt,
            "/home/cma/project"
        ));
        receipt.workspace_id = "wks-other".into();
        assert!(!valid_prepare_receipt(
            &request,
            &receipt,
            "/home/cma/project"
        ));
    }

    #[test]
    fn setup_receipts_require_exact_successful_command_proof() {
        let request = WorkspaceSetupRequest::new(
            "workspace:wks-one:setup:v1",
            "wks-one",
            "project",
            vec!["make setup".into()],
        );
        let mut receipt = SetupReceipt {
            operation_id: request.operation_id.clone(),
            request_sha256: request.request_sha256.clone(),
            workspace_id: request.workspace_id.clone(),
            commands: vec![CommandReceipt {
                index: 0,
                exit_code: 0,
                stdout_sha256: sha(),
                stderr_sha256: sha(),
            }],
        };
        assert!(valid_setup_receipt(&request, &receipt));
        receipt.commands[0].index = 1;
        assert!(!valid_setup_receipt(&request, &receipt));
    }
}
