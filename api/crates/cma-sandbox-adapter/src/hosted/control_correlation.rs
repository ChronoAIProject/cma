use sha2::{Digest as _, Sha256};

use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::{
    runtime_failure::WireValueError, runtime_ledger_maintenance::valid_sha256,
};
use super::reply_policy::{hosted_git_revision_id_valid, hosted_command_receipts_match};
use super::hosted_control_transport::{HostedMutation, HostedMutationReceipt};
use crate::acp_session_validation::validate as validate_session;
use crate::prepared_agent_resources::{validate_receipt, worktree_branch_operation};


use cma_runtime_wire::wire::v4;

pub fn validate_mutation_home(
    handle: &RuntimeHandle,
    test_home: Option<&str>,
    request: &HostedMutation,
    receipt: &HostedMutationReceipt,
) -> Result<(), WireValueError> {
    let (plan, resources, operation) = match (request, receipt) {
        (HostedMutation::OpenComplete(request), HostedMutationReceipt::OpenComplete(response)) => (
            &request.request.resources,
            &response.receipt.resources,
            Some(request.request.rt_op_id.as_str()),
        ),
        (
            HostedMutation::PrepareResources(request),
            HostedMutationReceipt::PrepareResources(response),
        ) => (
            &request.request.resources,
            &response.receipt.resources,
            None,
        ),
        _ => return Ok(()),
    };
    let home = super::hosted_control_transport::current_mutation_home(handle);
    // Direct transport fixtures use an explicit synthetic configured Home.
    let home = home.as_deref().or(test_home);
    let home = home.ok_or_else(|| {
        WireValueError::Rejected("runtime mutation requires the configured Home".into())
    })?;
    if validate_receipt(home, plan, resources, operation) {
        Ok(())
    } else {
        Err(WireValueError::Rejected("runtime returned mismatched agent resources".into()))
    }
}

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
    if expected_fence != actual_fence
        || expected_operation != actual_operation
        || !mutation_evidence_matches(request, receipt)
    {
        return Err(WireValueError::Rejected(
            "runtime returned an uncorrelated v4 mutation receipt".into(),
        ));
    }
    Ok(())
}

pub fn prepared_install_evidence_matches(
    plan: &v4::CommandPlan,
    receipt: &v4::BootstrapPreparedRuntimeReceipt,
) -> bool {
    receipt.install_request_sha256 == prepared_install_sha256(plan)
        && hosted_command_receipts_match(&receipt.install_commands, plan.commands.len())
}

pub fn prepared_install_sha256(plan: &v4::CommandPlan) -> String {
    // Match the durable install intent's versioned hash of the plan and bounds.
    let mut digest = Sha256::new();
    digest.update(b"chrono.install.request.v2\0");
    digest.update(plan.timeout_seconds.to_be_bytes());
    digest.update(plan.total_timeout_seconds.to_be_bytes());
    digest.update(plan.output_limit_bytes.to_be_bytes());
    digest.update(
        u32::try_from(plan.commands.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    for command in &plan.commands {
        digest.update(
            u32::try_from(command.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        digest.update(command.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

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
        ) => request.request.workspace_id == response.receipt.workspace_id,
        (HostedMutation::OpenComplete(request), HostedMutationReceipt::OpenComplete(response)) => {
            let receipt = &response.receipt;
            resources_match(
                &request.request.resources,
                &receipt.resources,
                Some(&request.request.rt_op_id),
            ) && validate_session(&receipt.conversation_id.0).is_ok()
        }
        (HostedMutation::PurgeSlot(request), HostedMutationReceipt::PurgeSlot(response)) => {
            request.request.slot == response.receipt.slot
        }
        (
            HostedMutation::RestoreAndReopen(request),
            HostedMutationReceipt::RestoreAndReopen(response),
        ) => {
            let plans = &request.request.agents;
            let outcomes = &response.receipt.agents;
            let mut seen = std::collections::BTreeSet::new();
            plans.len() == outcomes.len()
                && plans.iter().zip(outcomes).all(|(plan, outcome)| {
                    seen.insert(&plan.agent_id)
                        && match outcome {
                            v4::AgentReopenOutcome::Reopened(reopened) => {
                                reopened_matches(plan, reopened)
                            }
                            v4::AgentReopenOutcome::AgentFault(fault) => {
                                fault.agent_id == plan.agent_id && !fault.code.is_empty()
                            }
                        }
                })
        }
        (
            HostedMutation::PrepareResources(request),
            HostedMutationReceipt::PrepareResources(response),
        ) => {
            resources_match(
                &request.request.resources,
                &response.receipt.resources,
                None,
            ) && request.request.conversation_id == response.receipt.conversation_id
                && validate_session(&response.receipt.conversation_id.0)
                    .is_ok()
                && !response.receipt.output_stream_id.is_nil()
        }
        (HostedMutation::Restart(request), HostedMutationReceipt::Restart(response)) => {
            reopened_matches(&request.request.agent, &response.receipt.reopened)
        }
        (HostedMutation::Stop(request), HostedMutationReceipt::Stop(response)) => {
            request.request.slot == response.receipt.slot && response.receipt.live_processes == 0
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

fn workspace_matches(plan: &v4::WorkspacePlan, workspace: &v4::PublishedWorkspace) -> bool {
    workspace.workspace_id == plan.workspace_id
        && workspace.name == plan.name
        && std::path::Path::new(&workspace.path).is_absolute()
        && hosted_git_revision_id_valid(workspace.resolved_commit.as_bytes())
        && match &plan.source {
            cma_runtime_wire::workspace::WorkspaceSource::RepositorySnapshot { .. } => workspace
                .source_commit
                .as_deref()
                .is_some_and(|commit| hosted_git_revision_id_valid(commit.as_bytes())),
            cma_runtime_wire::workspace::WorkspaceSource::PublicRepositorySnapshot { commit, .. } => {
                workspace.source_commit.as_ref() == Some(commit)
            }
            _ => workspace.source_commit.is_none(),
        }
}

fn resources_match(
    plan: &v4::AgentResourcePlan,
    resources: &v4::PreparedAgentResources,
    creation_operation: Option<&str>,
) -> bool {
    resources.agent_id == plan.agent_id
        && std::path::Path::new(&resources.worktree_path).is_absolute()
        && std::path::Path::new(&resources.home).is_absolute()
        && worktree_branch_operation(&plan.worktree.name, &resources.branch)
            .is_some_and(|operation| {
                creation_operation.is_none_or(|expected| expected == operation)
            })
        && hosted_git_revision_id_valid(resources.base_commit.as_bytes())
        && (!hosted_git_revision_id_valid(plan.base.as_bytes()) || resources.base_commit == plan.base)
        && std::path::Path::new(&resources.worktree_path).ends_with(
            std::path::Path::new(&plan.worktree.workspace)
                .join(".worktrees")
                .join(&plan.worktree.name),
        )
        && std::path::Path::new(&resources.home).ends_with(
            std::path::Path::new(".cma/agents")
                .join(plan.agent_id.as_str())
                .join("home"),
        )
}

fn reopened_matches(plan: &v4::ReopenAgent, reopened: &v4::Reopened) -> bool {
    plan.agent_id == reopened.agent_id && plan.conversation_id == reopened.conversation_id
}

pub fn validate(request: &RequestFrame, response: &ResponseFrame) -> Result<(), WireValueError> {
    let correlated = match (request, response) {
        (RequestFrame::BrowserControl(request), ResponseFrame::BrowserControl(receipt)) => {
            request.agent_id == receipt.agent_id
                && request.boot_id == receipt.boot_id
                && request
                    .context_id
                    .as_ref()
                    .is_none_or(|value| *value == receipt.context_id)
                && receipt.control.operation_id == request.operation_id
                && uuid::Uuid::parse_str(&receipt.context_id).is_ok()
                && receipt.control.valid()
        }
        (RequestFrame::Browser(request), ResponseFrame::Browser(receipt)) => {
            request.agent_id == receipt.agent_id
                && request.boot_id == receipt.boot_id
                && receipt.observation.valid()
                && request.context_id.as_ref().is_none_or(|context| {
                    receipt.observation.context_id.as_ref() == Some(context)
                        || (receipt.observation.frame.is_none()
                            && matches!(
                                receipt.observation.state,
                                cma_runtime_wire::browser::BrowserState::Paused
                                    | cma_runtime_wire::browser::BrowserState::NotEnabled
                                    | cma_runtime_wire::browser::BrowserState::Unsupported
                            ))
                })
        }
        (
            RequestFrame::UploadAgentAttachment(upload),
            ResponseFrame::UploadAgentAttachment(receipt),
        ) => receipt.validate_for(&upload.request).is_ok(),
        (RequestFrame::ListAgentFiles(request), ResponseFrame::ListAgentFiles(receipt)) => {
            receipt.path == request.path
                && receipt.entries.len() <= cma_runtime_wire::agent_filesystem::MAX_AGENT_FILE_ENTRIES
                && receipt.entries.iter().all(|entry| {
                    cma_runtime_wire::agent_filesystem::valid_path(&entry.path)
                        && !entry.name.is_empty()
                        && !entry.name.contains('/')
                        && entry.name != "."
                        && entry.name != ".."
                        && entry.path
                            == if request.path.is_empty() {
                                entry.name.clone()
                            } else {
                                format!("{}/{}", request.path, entry.name)
                            }
                })
        }
        (RequestFrame::ReadAgentFile(request), ResponseFrame::ReadAgentFile(receipt)) => {
            receipt.path == request.path
                && receipt.size_bytes <= request.max_bytes
                && receipt.content().is_ok()
        }
        (RequestFrame::WriteAgentFile(request), ResponseFrame::WriteAgentFile(receipt)) => {
            receipt.path == request.path
                && receipt.size_bytes <= cma_runtime_wire::agent_filesystem::MAX_AGENT_FILE_BYTES
                && valid_sha256(&receipt.sha256)
                && request.content().is_ok_and(|bytes| {
                    receipt.size_bytes == bytes.len() as u64
                        && receipt.sha256 == format!("{:x}", Sha256::digest(bytes))
                })
        }
        (RequestFrame::RenameAgentFile(request), ResponseFrame::RenameAgentFile(receipt)) => {
            receipt.path == request.path && receipt.new_path == request.new_path
        }
        (RequestFrame::DeleteAgentFile(request), ResponseFrame::DeleteAgentFile(receipt)) => {
            receipt.path == request.path
        }
        (RequestFrame::CacheSkillArchive(request), ResponseFrame::CacheSkillArchive { sha256 }) => {
            sha256 == &request.sha256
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
        (RequestFrame::Resources, ResponseFrame::Resources(reading)) => reading
            .stall_permille
            .is_none_or(|permille| permille <= 1_000),
        (_, ResponseFrame::Failure(failure)) => failure.operation == request.operation(),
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
