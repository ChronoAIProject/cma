
#[doc(hidden)]
#[macro_export]
macro_rules! hosted_memory_prepared_bootstrap_binding {
    () => {
use super::{state, MemoryRuntime};
use crate::wire::{v4, ResponseFrame, WireFailure, WireOperation};
use crate::{AdapterError, PreparedAgentStatus, PreparedAgentStatusRequest};

pub(super) fn bootstrap_prepared(
    runtime: &mut MemoryRuntime,
    request: &v4::BootstrapPreparedRuntimePayload,
) -> crate::Result<v4::BootstrapPreparedRuntimeReceipt> {
    super::bootstrap::validate_commands(&request.install)?;
    let install_request_sha256 =
        super::super::control_correlation::prepared_install_sha256(&request.install);
    if let Some(receipt) = &runtime.prepared_install {
        if receipt.rt_op_id == request.rt_op_id
            && receipt.install_request_sha256 == install_request_sha256
        {
            return Ok(receipt.clone());
        }
    }
    if runtime.installation_ready || runtime.credential_delivered {
        return Err(AdapterError::OperationIdentityConflict(
            "runtime installation already completed".into(),
        ));
    }
    let receipt = v4::BootstrapPreparedRuntimeReceipt {
        rt_op_id: request.rt_op_id.clone(),
        install_request_sha256,
        install_commands: state::successful_commands(&request.install.commands),
    };
    runtime.installation_ready = true;
    runtime.prepared_install = Some(receipt.clone());
    Ok(receipt)
}

pub(super) fn inspect_prepared_agent(
    runtime: &mut MemoryRuntime,
    request: PreparedAgentStatusRequest,
) -> crate::Result<ResponseFrame> {
    request.validate()?;
    let identity = state::runtime_identity(runtime)?;
    if identity.sandbox_id != request.sandbox_id
        || identity.generation != request.generation
        || identity.home_identity != request.home_identity
        || identity.boot_id != request.boot_id
    {
        return prepared_refused(
            "prepared_agent_identity_invalid",
            "prepared agent status does not match this runtime boot or identity",
        );
    }
    if !runtime.installation_ready || runtime.credential_delivered {
        return prepared_refused(
            "prepared_agent_not_unowned",
            "prepared runtime is not in the unowned installed phase",
        );
    }
    let Some(binding) = runtime
        .worktree_bindings
        .get(&request.slot)
        .filter(|binding| binding.workspace_id == request.workspace_id)
    else {
        return prepared_refused(
            "prepared_agent_slot_invalid",
            "prepared agent slot binding is absent",
        );
    };
    let worktree_key = (
        binding.worktree.workspace.clone(),
        binding.worktree.name.clone(),
    );
    if runtime.removed_workspaces.contains(&request.workspace_id)
        || runtime.purged_slots.contains_key(&request.slot)
        || !runtime.homes.contains_key(&request.slot)
        || runtime
            .worktrees
            .get(&worktree_key)
            .is_none_or(|resources| resources.agent_id != request.slot)
    {
        return prepared_refused(
            "prepared_agent_slot_invalid",
            "prepared agent slot resources do not match this workspace",
        );
    }
    runtime.ledger.verify_prepared_slot_authority(
        &request.workspace_id,
        &request.slot,
        &request.open_rt_op_id,
        &identity,
        request.authority_fence,
    )?;
    let Some(agent) = runtime.agents.get_mut(&request.slot) else {
        return prepared_refused(
            "prepared_agent_not_live",
            "prepared agent process is not live",
        );
    };
    if !agent.running {
        return prepared_refused(
            "prepared_agent_not_live",
            "prepared agent process has exited",
        );
    }
    if agent.boot_id != runtime.boot_id
        || agent.rt_op_id != request.open_rt_op_id
        || agent.conversation_id != request.conversation_id
    {
        return prepared_refused(
            "prepared_agent_session_mismatch",
            "prepared agent process does not match the accepted open operation or conversation",
        );
    }
    if request.authority_fence < agent.accepted_fence
        || request.authority_fence < agent.prepared_probe_fence
    {
        return prepared_refused(
            "prepared_agent_stale_fence",
            "prepared agent status authority fence is behind a newer preparation claim",
        );
    }
    agent.prepared_probe_fence = request.authority_fence;
    let status = PreparedAgentStatus {
        sandbox_id: request.sandbox_id.clone(),
        generation: request.generation,
        home_identity: request.home_identity.clone(),
        boot_id: request.boot_id.clone(),
        workspace_id: request.workspace_id.clone(),
        slot: request.slot.clone(),
        open_rt_op_id: request.open_rt_op_id.clone(),
        conversation_id: request.conversation_id.clone(),
        authority_fence: request.authority_fence,
    };
    status.validate_for(&request)?;
    Ok(ResponseFrame::PreparedAgentStatus(status))
}

fn prepared_refused(code: &str, detail: &str) -> crate::Result<ResponseFrame> {
    Ok(ResponseFrame::Failure(WireFailure {
        operation: WireOperation::PreparedAgentStatus,
        code: code.to_owned(),
        detail: detail.to_owned(),
        retryable: false,
    }))
}
    };
}
