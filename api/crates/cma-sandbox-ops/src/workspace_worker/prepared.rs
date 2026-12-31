//! Qualify durable preparation receipts after one fresh observation of the retained runtime.
use layer2_core::sandbox::store::{SandboxStoreError, WorkspacePreparationCompletion};
use layer2_core::sandbox::{Sandbox, Workspace, WorkspaceOrigin, WorkspaceSource};
use layer3_adapter::{
    AdapterError, RuntimeInspection, SandboxAdapter, SetupReceipt, WorkspaceReceipt,
    WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource as RuntimeWorkspaceSource,
};

use crate::runtime_attachment::retained_runtime_request;

use super::prepared_rules::{
    admits_prepared_publication, admits_prepared_transfer, matches_prepared_command,
    matches_prepared_command_count, matches_prepared_observation, matches_prepared_tree,
    prepared_readiness, same_workspace_receipt_key, valid_commit, ObservedRuntime,
    PreparedReadiness, PreparedSource, WorkspaceReceiptKey,
};

// formal: blocked — Project the legacy Workspace origin and its optional recovery state. | layer2-core WorkspaceOrigin and WorkspaceWorkState | admits_prepared_transfer proves both admission conditions. | prepared_workspace::only_the_first_profile_workspace_can_transfer
pub fn transfer_is_eligible(workspace: &Workspace) -> bool {
    let profile_index = match workspace.origin {
        WorkspaceOrigin::SandboxProfile { index } => Some(index),
        _ => None,
    };
    admits_prepared_transfer(profile_index, workspace.work.prepare_recovery.is_some())
}

// formal: blocked — Inspect the retained runtime once before accepting preparation evidence. | async SandboxAdapter, Instant and tracing | validate_prepared_inspection applies the proved observation and readiness rules before publication. | prepared_workspace::inspects_exact_retained_runtime_once
pub async fn inspect_prepared(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
    deployment_id: &str,
) -> layer3_adapter::Result<()> {
    let binding = sandbox
        .runtime
        .as_ref()
        .ok_or_else(|| AdapterError::Rejected("prepared runtime missing".into()))?;
    let request = retained_runtime_request(sandbox, binding, deployment_id)?;
    let started = std::time::Instant::now();
    let result = adapter.inspect_runtime(&request).await;
    tracing::info!(sandbox_id = %sandbox.id, elapsed_ms = started.elapsed().as_millis() as u64, succeeded = result.is_ok(), "Prepared Workspace runtime inspection completed");
    let inspected =
        result?.ok_or_else(|| AdapterError::Unavailable("prepared runtime absent".into()))?;
    validate_prepared_inspection(sandbox, &inspected)
}

#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: blocked — Qualify the provider observation and retained process before accepting receipts. | RuntimeInspection and Sandbox::runtime_process_matches | matches_prepared_observation and prepared_readiness prove the exact identity, readiness and refusal order. | prepared_workspace::runtime_inspection_preserves_refusal_order
pub fn validate_prepared_inspection(
    sandbox: &Sandbox,
    inspected: &RuntimeInspection,
) -> layer3_adapter::Result<()> {
    let binding = sandbox
        .runtime
        .as_ref()
        .ok_or_else(|| AdapterError::Rejected("prepared runtime missing".into()))?;
    let status = inspected
        .status
        .as_ref()
        .ok_or_else(|| AdapterError::Rejected("prepared runtime status missing".into()))?;
    let observation = &inspected.observation;
    if !matches_prepared_observation(
        ObservedRuntime {
            handle: observation.handle.as_str(),
            sandbox_id: &observation.sandbox_id,
            generation: observation.generation,
            running: observation.lifecycle.is_running(),
        },
        &binding.runtime_id,
        sandbox.id.as_str(),
        binding.provision_generation,
        binding.boot_id.is_some(),
    ) {
        return Err(AdapterError::Unavailable(
            "prepared Workspace runtime is no longer ready".into(),
        ));
    }
    match prepared_readiness(
        sandbox.runtime_process_matches(status).ok(),
        status.installation_ready,
        status.credential_ready,
        status.restore_pending,
    ) {
        PreparedReadiness::Ready => Ok(()),
        PreparedReadiness::InvalidIdentity => Err(AdapterError::Rejected(
            "prepared runtime identity invalid".into(),
        )),
        PreparedReadiness::Unavailable => Err(AdapterError::Unavailable(
            "prepared Workspace runtime is no longer ready".into(),
        )),
    }
}

// formal: blocked — Reconstruct the admitted preparation requests and check their stored receipts. | Workspace profile command lists, formatted request keys and wire request digest constructors | admits_prepared_publication, valid_prepare_receipt and valid_setup_receipt qualify the exact eligible inputs and evidence. | prepared_workspace::publication_requires_exact_empty_workspace_receipts
pub fn accepts_prepared_completion(
    workspace: &Workspace,
    completed: &WorkspacePreparationCompletion,
) -> Result<bool, SandboxStoreError> {
    let execution = workspace
        .work
        .execution
        .ok_or_else(|| SandboxStoreError::Corrupt("prepared Workspace execution missing".into()))?;
    let prepare = WorkspaceRequest::with_clone_depth(
        format!("workspace:{}:prepare:v1", workspace.id),
        workspace.id.to_string(),
        workspace.name.clone(),
        RuntimeWorkspaceSource::Init,
        execution.clone_depth,
    );
    let setup = WorkspaceSetupRequest::with_timeouts(
        format!("workspace:{}:setup:v1", workspace.id),
        workspace.id.to_string(),
        workspace.name.clone(),
        workspace.profile.content.preparation_commands(),
        execution.command_timeout_seconds,
        execution.total_timeout_seconds,
        layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
    );
    Ok(admits_prepared_publication(
        workspace.source == WorkspaceSource::Empty,
        setup.commands.len(),
        workspace.profile.content.credential_commands().len(),
        valid_prepare_receipt(&prepare, &completed.prepare, &workspace.path),
        valid_setup_receipt(&setup, &completed.setup),
    ))
}

// formal: blocked — Borrow the wire request and prepare receipt and qualify their exact source evidence. | layer3-adapter WorkspaceRequest and WorkspaceReceipt | The key, tree, source and hexadecimal policies are proved over borrowed fields. | prepared_workspace::prepare_receipts_bind_the_entire_request_identity
pub fn valid_prepare_receipt(
    request: &WorkspaceRequest,
    receipt: &WorkspaceReceipt,
    expected_path: &str,
) -> bool {
    same_workspace_receipt_key(
        WorkspaceReceiptKey {
            operation_id: &request.operation_id,
            request_sha256: &request.request_sha256,
            workspace_id: &request.workspace_id,
        },
        WorkspaceReceiptKey {
            operation_id: &receipt.operation_id,
            request_sha256: &receipt.request_sha256,
            workspace_id: &receipt.workspace_id,
        },
    ) && matches_prepared_tree(
        &request.name,
        expected_path,
        &receipt.name,
        &receipt.path,
        valid_commit(receipt.resolved_commit.as_bytes()),
        match &request.source {
            RuntimeWorkspaceSource::RepositorySnapshot { reference, .. } => {
                if request.repository_connection_id.is_some() {
                    PreparedSource::ConnectedRepository(reference.as_deref())
                } else {
                    PreparedSource::UnpinnedRepository
                }
            }
            RuntimeWorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
                PreparedSource::PublicSnapshot(commit)
            }
            _ => PreparedSource::NoSourceCommit,
        },
        receipt.source_commit.as_deref(),
        receipt
            .source_commit
            .as_deref()
            .is_some_and(|value| valid_commit(value.as_bytes())),
    )
}

// formal: blocked — Walk the wire setup receipt's commands in order. | layer3-adapter SetupReceipt, WorkspaceSetupRequest and iterator over CommandReceipt | The key, count and per-command ordinal, exit and digest conditions are proved. | prepared_workspace::setup_receipts_require_exact_successful_command_proof
pub fn valid_setup_receipt(request: &WorkspaceSetupRequest, receipt: &SetupReceipt) -> bool {
    same_workspace_receipt_key(
        WorkspaceReceiptKey {
            operation_id: &request.operation_id,
            request_sha256: &request.request_sha256,
            workspace_id: &request.workspace_id,
        },
        WorkspaceReceiptKey {
            operation_id: &receipt.operation_id,
            request_sha256: &receipt.request_sha256,
            workspace_id: &receipt.workspace_id,
        },
    ) && matches_prepared_command_count(request.commands.len(), receipt.commands.len())
        && receipt
            .commands
            .iter()
            .enumerate()
            .all(|(position, command)| {
                matches_prepared_command(
                    position,
                    command.index,
                    command.exit_code,
                    command.stdout_sha256.as_bytes(),
                    command.stderr_sha256.as_bytes(),
                )
            })
}
