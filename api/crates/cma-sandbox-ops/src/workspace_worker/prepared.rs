//! Qualify durable preparation receipts after one fresh observation of the retained runtime.
use layer2_core::sandbox::store::{SandboxStoreError, WorkspacePreparationCompletion};
use layer2_core::sandbox::{Sandbox, Workspace, WorkspaceOrigin, WorkspaceSource};
use layer3_adapter::{
    AdapterError, RuntimeInspection, SandboxAdapter, SetupReceipt, WorkspaceReceipt,
    WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource as RuntimeWorkspaceSource,
};

use crate::reconciliation_telemetry_rules::telemetry_millis;
use crate::runtime_attachment::retained_runtime_request;

use super::prepared_rules::{
    admits_prepared_publication, admits_prepared_transfer, matches_prepared_observation,
    matches_prepared_receipt, matches_prepared_setup, prepared_publication_inputs,
    prepared_readiness, ObservedRuntime, PreparedOperationNames, PreparedPublicationSource,
    PreparedReadiness, PreparedTreeReceipt, WorkspaceReceiptKey,
};

// formal: blocked — Project the legacy Workspace origin and its optional recovery state. | layer2-core WorkspaceOrigin and WorkspaceWorkState | admits_prepared_transfer proves both admission conditions. | prepared_workspace::only_the_first_profile_workspace_can_transfer
pub fn transfer_is_eligible(workspace: &Workspace) -> bool {
    let profile_index = match workspace.origin {
        WorkspaceOrigin::SandboxProfile { index } => Some(index),
        _ => None,
    };
    admits_prepared_transfer(profile_index, workspace.work.prepare_recovery.is_some())
}

// formal: blocked — Inspect the retained runtime once before accepting preparation evidence. | async SandboxAdapter, Instant and tracing | telemetry_millis preserves elapsed millisecond narrowing, and validate_prepared_inspection checks the observed runtime. | prepared_workspace::inspects_exact_retained_runtime_once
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
    tracing::info!(sandbox_id = %sandbox.id, elapsed_ms = telemetry_millis(started.elapsed().as_nanos()), succeeded = result.is_ok(), "Prepared Workspace runtime inspection completed");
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

// formal: core — Build both Wire requests with the proved operation names, qualify their actual receipts and apply the rule to the retained source. | workspace_worker::prepared_rules::admits_prepared_publication
pub fn accepts_prepared_completion(
    workspace: &Workspace,
    completed: &WorkspacePreparationCompletion,
) -> Result<bool, SandboxStoreError> {
    let (execution, PreparedOperationNames { prepare, setup }) =
        prepared_publication_inputs(workspace.id.as_str(), workspace.work.execution).ok_or_else(
            || SandboxStoreError::Corrupt("prepared Workspace execution missing".into()),
        )?;
    let prepare = WorkspaceRequest::with_clone_depth(
        prepare,
        workspace.id.to_string(),
        workspace.name.clone(),
        RuntimeWorkspaceSource::Init,
        execution.clone_depth,
    );
    let setup = WorkspaceSetupRequest::with_timeouts(
        setup,
        workspace.id.to_string(),
        workspace.name.clone(),
        workspace.profile.content.preparation_commands(),
        execution.command_timeout_seconds,
        execution.total_timeout_seconds,
        layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
    );
    let source = match workspace.source {
        WorkspaceSource::Empty => PreparedPublicationSource::Empty,
        WorkspaceSource::RepositorySnapshot { .. }
        | WorkspaceSource::PublicRepositorySnapshot { .. }
        | WorkspaceSource::GitRepository { .. } => PreparedPublicationSource::Repository,
    };
    Ok(admits_prepared_publication(
        source,
        setup.commands.len(),
        workspace.profile.content.credential_commands().len(),
        valid_prepare_receipt(&prepare, &completed.prepare, &workspace.path),
        valid_setup_receipt(&setup, &completed.setup),
    ))
}

// formal: core — Qualify the actual Wire prepare request against the borrowed receipt fields and stored Workspace path | workspace_worker::prepared_rules::matches_prepared_receipt
pub fn valid_prepare_receipt(
    request: &WorkspaceRequest,
    receipt: &WorkspaceReceipt,
    expected_path: &str,
) -> bool {
    matches_prepared_receipt(
        request,
        expected_path,
        PreparedTreeReceipt {
            key: WorkspaceReceiptKey {
                operation_id: &receipt.operation_id,
                request_sha256: &receipt.request_sha256,
                workspace_id: &receipt.workspace_id,
            },
            name: &receipt.name,
            path: &receipt.path,
            resolved_commit: &receipt.resolved_commit,
            source_commit: receipt.source_commit.as_deref(),
        },
    )
}

// formal: core — Pass the actual setup request, receipt identity and entire command sequence to the verified receipt check | workspace_worker::prepared_rules::matches_prepared_setup
pub fn valid_setup_receipt(request: &WorkspaceSetupRequest, receipt: &SetupReceipt) -> bool {
    matches_prepared_setup(
        request,
        WorkspaceReceiptKey {
            operation_id: &receipt.operation_id,
            request_sha256: &receipt.request_sha256,
            workspace_id: &receipt.workspace_id,
        },
        &receipt.commands,
    )
}
