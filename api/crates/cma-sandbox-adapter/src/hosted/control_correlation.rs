use sha2::{Digest as _, Sha256};

use super::control_correlation_policy::{
    file_read_receipt_matches, hosted_browser_control_refs_match, hosted_browser_observation_context_matches,
    hosted_browser_receiver_matches, hosted_file_list_entry_matches, hosted_file_list_receipt_matches,
    hosted_file_mutation_paths_match, hosted_receipt_digest_matches, hosted_file_write_size_matches,
    hosted_mutation_admission, hosted_prepared_install_evidence, hosted_prepared_session_matches,
    hosted_resource_stall_valid,
    hosted_reopen_batch_matches, hosted_reopen_receipt_matches, hosted_resource_receipt_admission, HostedResourceReceiptFacts, HostedResourceReceiptPlan,
    hosted_resource_slot_matches, hosted_stop_receipt_matches,
    hosted_workspace_receipt_admission, WorkspaceReceiptView,
    prepared_slot_workspace_matches, HostedReopenOutcome, HostedWorkspaceSource,
};
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::{
    runtime_failure::WireValueError, runtime_ledger_maintenance::valid_sha256,
};
use super::reply_policy::hosted_command_receipts_match;
use super::hosted_control_transport::{HostedMutation, HostedMutationReceipt};
use crate::acp_session_validation::validate as validate_session;
use crate::prepared_agent_resources::{validate_receipt, worktree_branch_operation};


use cma_runtime_wire::wire::v4;

// formal: core — Select the actual resource-bearing receipt, prefer the configured Home, and require the complete resource evidence. | hosted::control_correlation_policy::hosted_mutation_home_admission
pub fn validate_mutation_home(
    handle: &RuntimeHandle,
    test_home: Option<&str>,
    request: &HostedMutation,
    receipt: &HostedMutationReceipt,
) -> Result<(), WireValueError> {
    use super::control_correlation_policy::{hosted_mutation_home_admission, HostedMutationHomeFacts::*, HostedMutationHomePlan::*};
    let resources = match (request, receipt) {
        (HostedMutation::OpenComplete(request), HostedMutationReceipt::OpenComplete(response)) => Some((
            &request.request.resources,
            &response.receipt.resources,
            Some(request.request.rt_op_id.as_str()),
        )),
        (
            HostedMutation::PrepareResources(request),
            HostedMutationReceipt::PrepareResources(response),
        ) => Some((
            &request.request.resources,
            &response.receipt.resources,
            None,
        )),
        _ => None,
    };
    let (plan, resources, operation) = match (hosted_mutation_home_admission(resources.is_some(), BeforeHome), resources) {
        (Accepted, _) => return Ok(()),
        (ReadHome, Some(resources)) => resources,
        _ => unreachable!("the resource receipt route has no Home observation yet"),
    };
    let configured = super::hosted_control_transport::current_mutation_home(handle);
    // Direct transport fixtures use an explicit synthetic configured Home.
    let home = match hosted_mutation_home_admission(true, Home { configured: configured.as_deref(), fixture: test_home }) {
        InspectReceipt(home) => home,
        MissingHome => return Err(WireValueError::Rejected("runtime mutation requires the configured Home".into())),
        _ => unreachable!("the configured Home observation has been supplied"),
    };
    match hosted_mutation_home_admission(true, Receipt(validate_receipt(home, plan, resources, operation))) {
        Accepted => Ok(()),
        Mismatch => Err(WireValueError::Rejected("runtime returned mismatched agent resources".into())),
        _ => unreachable!("the resource receipt observation has been supplied"),
    }
}

// formal: core — Correlate the actual authority and operation first, then inspect the complete variant-specific receipt. | hosted::control_correlation_policy::hosted_mutation_admission
pub fn validate_mutation(
    request: &HostedMutation,
    receipt: &HostedMutationReceipt,
) -> Result<(), WireValueError> {
    let (expected_fence, expected_operation, _) = request.authority();
    let (actual_fence, actual_operation) = match receipt {
        HostedMutationReceipt::Bootstrap(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::BootstrapPrepared(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::InitializeWorkspace(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::RemoveWorkspace(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::OpenComplete(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::PurgeSlot(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::RestoreAndReopen(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::PrepareResources(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::Restart(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::Stop(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::InstallSkill(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
        HostedMutationReceipt::RotateCredential(response) => {
            (response.authority_fence, response.receipt.rt_op_id.as_str())
        }
    };
    if !hosted_mutation_admission(
        expected_fence,
        expected_operation,
        actual_fence,
        actual_operation,
        || mutation_evidence_matches(request, receipt),
    ) {
        return Err(WireValueError::Rejected(
            "runtime returned an uncorrelated v4 mutation receipt".into(),
        ));
    }
    Ok(())
}

// formal: core — Bind the exact computed request digest and complete command receipt disposition. | hosted::control_correlation_policy::hosted_prepared_install_evidence
pub fn prepared_install_evidence_matches(
    plan: &v4::CommandPlan,
    receipt: &v4::BootstrapPreparedRuntimeReceipt,
) -> bool {
    hosted_prepared_install_evidence(&prepared_install_sha256(plan), &receipt.install_request_sha256, &receipt.install_commands, plan.commands.len())
}

// formal: core — Stream the original complete command-plan frame to SHA-256, then render the digest. | hosted::install_request_framing::encode_install_request
pub fn prepared_install_sha256(plan: &v4::CommandPlan) -> String {
    let mut digest = Sha256::new();
    super::install_request_framing::encode_install_request(
        &mut digest,
        plan.timeout_seconds,
        plan.total_timeout_seconds,
        plan.output_limit_bytes,
        &plan.commands,
    );
    let bytes: [u8; 32] = digest.finalize().into();
    cma_runtime_wire::byte_sink::digest_hex(&bytes)
}

// formal: open — Check the complete matching mutation variant and ordered receipt fields. | hosted::control_correlation_policy::hosted_mutation_evidence_admission
fn mutation_evidence_matches(request: &HostedMutation, receipt: &HostedMutationReceipt) -> bool {
    match (request, receipt) {
        (HostedMutation::Bootstrap(request), HostedMutationReceipt::Bootstrap(response)) => {
            let request = &request.request;
            let receipt = &response.receipt;
            workspace_matches(&request.default_workspace, &receipt.default_workspace)
                && hosted_command_receipts_match(
                    &receipt.install_commands,
                    request.install.commands.len(),
                )
        }
        (
            HostedMutation::BootstrapPrepared(request),
            HostedMutationReceipt::BootstrapPrepared(response),
        ) => prepared_install_evidence_matches(&request.request.install, &response.receipt),
        (
            HostedMutation::InitializeWorkspace(request),
            HostedMutationReceipt::InitializeWorkspace(response),
        ) => {
            let request = &request.request;
            let receipt = &response.receipt;
            workspace_matches(&request.workspace, &receipt.workspace)
                && hosted_command_receipts_match(&receipt.setup_commands, request.setup.commands.len())
        }
        (
            HostedMutation::RemoveWorkspace(request),
            HostedMutationReceipt::RemoveWorkspace(response),
        ) => prepared_slot_workspace_matches(&request.request.workspace_id, &response.receipt.workspace_id),
        (HostedMutation::OpenComplete(request), HostedMutationReceipt::OpenComplete(response)) => {
            let receipt = &response.receipt;
            resources_match(
                &request.request.resources,
                &receipt.resources,
                Some(&request.request.rt_op_id),
            ) && validate_session(&receipt.conversation_id.0).is_ok()
        }
        (HostedMutation::PurgeSlot(request), HostedMutationReceipt::PurgeSlot(response)) => {
            hosted_resource_slot_matches(request.request.slot.as_str(), response.receipt.slot.as_str())
        }
        (
            HostedMutation::RestoreAndReopen(request),
            HostedMutationReceipt::RestoreAndReopen(response),
        ) => {
            let plans: Vec<_> = request
                .request
                .agents
                .iter()
                .map(|plan| (plan.agent_id.as_str(), plan.conversation_id.0.as_ref()))
                .collect();
            let outcomes: Vec<_> = response
                .receipt
                .agents
                .iter()
                .map(|outcome| match outcome {
                    v4::AgentReopenOutcome::Reopened(reopened) => (
                        reopened.agent_id.as_str(),
                        HostedReopenOutcome::Reopened(reopened.conversation_id.0.as_ref()),
                    ),
                    v4::AgentReopenOutcome::AgentFault(fault) => (
                        fault.agent_id.as_str(),
                        HostedReopenOutcome::Fault(&fault.code),
                    ),
                })
                .collect();
            hosted_reopen_batch_matches(&plans, &outcomes)
        }
        (
            HostedMutation::PrepareResources(request),
            HostedMutationReceipt::PrepareResources(response),
        ) => {
            resources_match(
                &request.request.resources,
                &response.receipt.resources,
                None,
            ) && hosted_prepared_session_matches(
                request.request.conversation_id.0.as_ref(),
                response.receipt.conversation_id.0.as_ref(),
                response.receipt.output_stream_id.as_bytes(),
            )
        }
        (HostedMutation::Restart(request), HostedMutationReceipt::Restart(response)) => {
            reopened_matches(&request.request.agent, &response.receipt.reopened)
        }
        (HostedMutation::Stop(request), HostedMutationReceipt::Stop(response)) => {
            hosted_stop_receipt_matches(
                request.request.slot.as_str(),
                response.receipt.slot.as_str(),
                response.receipt.live_processes,
            )
        }
        (HostedMutation::InstallSkill(request), HostedMutationReceipt::InstallSkill(response)) => {
            response.receipt.installed.matches(&request.request.install)
        }
        (
            HostedMutation::RotateCredential(_),
            HostedMutationReceipt::RotateCredential(response),
        ) => response.receipt.installed,
        _ => false,
    }
}

// formal: core — Bind the actual Workspace identity, absolute-path observation and both commit fields together. | hosted::control_correlation_policy::hosted_workspace_receipt_admission
fn workspace_matches(plan: &v4::WorkspacePlan, workspace: &v4::PublishedWorkspace) -> bool {
    let source = match &plan.source {
        cma_runtime_wire::workspace::WorkspaceSource::RepositorySnapshot { .. } => HostedWorkspaceSource::Snapshot,
        cma_runtime_wire::workspace::WorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
            HostedWorkspaceSource::PublicSnapshot(commit)
        }
        cma_runtime_wire::workspace::WorkspaceSource::Init | cma_runtime_wire::workspace::WorkspaceSource::Clone { .. } => {
            HostedWorkspaceSource::None
        }
    };
    hosted_workspace_receipt_admission(&plan.workspace_id, &plan.name, source, WorkspaceReceiptView {
        id: &workspace.workspace_id,
        name: &workspace.name,
        resolved_commit: workspace.resolved_commit.as_bytes(),
        source_commit: workspace.source_commit.as_deref(),
        absolute_path: std::path::Path::new(&workspace.path).is_absolute(),
    })
}

// formal: core — Validate the complete original resource receipt with the actual standard-library absolute and suffix path observations. | hosted::control_correlation_policy::hosted_resource_receipt_admission
fn resources_match(
    plan: &v4::AgentResourcePlan,
    resources: &v4::PreparedAgentResources,
    creation_operation: Option<&str>,
) -> bool {
    use HostedResourceReceiptFacts::*;
    use HostedResourceReceiptPlan::*;
    let decide = |facts| hosted_resource_receipt_admission(
        plan.agent_id.as_str(), resources.agent_id.as_str(), creation_operation,
        &plan.base, &resources.base_commit, facts,
    );
    let worktree_path = std::path::Path::new(&resources.worktree_path);
    let home_path = std::path::Path::new(&resources.home);
    let mut step = decide(InspectShape);
    loop {
        step = match step {
            Refuse => return false,
            Accept => return true,
            ReadShape => {
                let worktree_absolute = worktree_path.is_absolute();
                let home_absolute = worktree_absolute && home_path.is_absolute();
                decide(PathShape { worktree_absolute, home_absolute })
            }
            ReadBranch => decide(LookupBranch(worktree_branch_operation(&plan.worktree.name, &resources.branch))),
            ReadWorktreeSuffix => decide(InspectWorktreeSuffix(worktree_path.ends_with(
                std::path::Path::new(&plan.worktree.workspace).join(".worktrees").join(&plan.worktree.name),
            ))),
            ReadHomeSuffix => decide(InspectHomeSuffix(home_path.ends_with(
                std::path::Path::new(".cma/agents").join(plan.agent_id.as_str()).join("home"),
            ))),
        };
    }
}

// formal: core — Compare the original Agent and conversation with the reopened receipt. | hosted::control_correlation_policy::hosted_reopen_receipt_matches
fn reopened_matches(plan: &v4::ReopenAgent, reopened: &v4::Reopened) -> bool {
    hosted_reopen_receipt_matches(
        plan.agent_id.as_str(),
        reopened.agent_id.as_str(),
        plan.conversation_id.0.as_ref(),
        HostedReopenOutcome::Reopened(reopened.conversation_id.0.as_ref()),
    )
}

// formal: open — Join exact operation and variant-specific reply validation before constructing the refusal. | hosted::control_correlation_policy::hosted_reply_admission
pub fn validate(request: &RequestFrame, response: &ResponseFrame) -> Result<(), WireValueError> {
    let correlated = match (request, response) {
        (RequestFrame::BrowserControl(request), ResponseFrame::BrowserControl(receipt)) => {
            hosted_browser_receiver_matches(
                request.agent_id.as_str(), &request.boot_id, receipt.agent_id.as_str(), &receipt.boot_id,
            ) && hosted_browser_control_refs_match(
                request.context_id.as_deref(), &receipt.context_id,
                request.operation_id.as_deref(), receipt.control.operation_id.as_deref(),
            ) && uuid::Uuid::parse_str(&receipt.context_id).is_ok()
                && receipt.control.valid()
        }
        (RequestFrame::Browser(request), ResponseFrame::Browser(receipt)) => {
            hosted_browser_receiver_matches(
                request.agent_id.as_str(), &request.boot_id, receipt.agent_id.as_str(), &receipt.boot_id,
            ) && receipt.observation.valid()
                && hosted_browser_observation_context_matches(
                    request.context_id.as_deref(), receipt.observation.context_id.as_deref(),
                    receipt.observation.state, receipt.observation.frame.is_some(),
                )
        }
        (
            RequestFrame::UploadAgentAttachment(upload),
            ResponseFrame::UploadAgentAttachment(receipt),
        ) => receipt.validate_for(&upload.request).is_ok(),
        (RequestFrame::ListAgentFiles(request), ResponseFrame::ListAgentFiles(receipt)) => {
            hosted_file_list_receipt_matches(
                &request.path, &receipt.path, receipt.entries.len(), cma_runtime_wire::agent_filesystem::MAX_AGENT_FILE_ENTRIES,
            ) && receipt.entries.iter().all(|entry| {
                cma_runtime_wire::agent_filesystem::valid_path(&entry.path)
                    && hosted_file_list_entry_matches(
                        request.path.as_bytes(), entry.name.as_bytes(), entry.path.as_bytes(),
                    )
            })
        }
        (RequestFrame::ReadAgentFile(request), ResponseFrame::ReadAgentFile(receipt)) => {
            file_read_receipt_matches(&request.path, &receipt.path, request.max_bytes, receipt.size_bytes)
                && receipt.content().is_ok()
        }
        (RequestFrame::WriteAgentFile(request), ResponseFrame::WriteAgentFile(receipt)) => {
            file_read_receipt_matches(
                &request.path, &receipt.path, cma_runtime_wire::agent_filesystem::MAX_AGENT_FILE_BYTES, receipt.size_bytes,
            ) && valid_sha256(&receipt.sha256)
                && request.content().is_ok_and(|bytes| {
                    let decoded_size = bytes.len() as u64;
                    hosted_file_write_size_matches(decoded_size, receipt.size_bytes)
                        && hosted_receipt_digest_matches(
                            &format!("{:x}", Sha256::digest(bytes)), &receipt.sha256,
                        )
                })
        }
        (RequestFrame::RenameAgentFile(request), ResponseFrame::RenameAgentFile(receipt)) => {
            hosted_file_mutation_paths_match(
                &request.path, &receipt.path, Some((&request.new_path, &receipt.new_path)),
            )
        }
        (RequestFrame::DeleteAgentFile(request), ResponseFrame::DeleteAgentFile(receipt)) => {
            hosted_file_mutation_paths_match(&request.path, &receipt.path, None)
        }
        (RequestFrame::CacheSkillArchive(request), ResponseFrame::CacheSkillArchive { sha256 }) => {
            hosted_receipt_digest_matches(&request.sha256, sha256)
        }
        (RequestFrame::ToolProxyStatus(request), ResponseFrame::ToolProxyStatus(receipt)) => {
            receipt.validate_for(request).is_ok()
        }
        (RequestFrame::RuntimeStatus(request), ResponseFrame::RuntimeStatus(receipt)) => {
            receipt.validate_for(request).is_ok()
        }
        (
            RequestFrame::PreparedAgentStatus(request),
            ResponseFrame::PreparedAgentStatus(receipt),
        ) => receipt.validate_for(request).is_ok(),
        (RequestFrame::Resources, ResponseFrame::Resources(reading)) => {
            hosted_resource_stall_valid(reading.stall_permille)
        }
        (_, ResponseFrame::Failure(failure)) => {
            super::exchange_policy::exchange_reply_matches(request.operation(), Some(failure.operation))
        }
        _ => false,
    };
    if correlated {
        Ok(())
    } else {
        Err(WireValueError::Rejected(format!(
            "runtime returned an uncorrelated {:?} response",
            request.operation()
        )))
    }
}
