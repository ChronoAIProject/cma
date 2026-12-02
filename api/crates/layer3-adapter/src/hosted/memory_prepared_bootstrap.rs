use super::{state, MemoryRuntime};
use crate::{wire::v4, AdapterError};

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

pub(super) fn require_workspace_initialization(
    runtime: &MemoryRuntime,
    request: &v4::InitializeWorkspacePayload,
) -> crate::Result<()> {
    let prepared_workspace = request.workspace.name == "workspace"
        && request.workspace.source == crate::WorkspaceSource::Init
        && request.workspace.repository_connection_id.is_none()
        && request.setup.commands.is_empty();
    if prepared_workspace {
        require_preparation(runtime)
    } else {
        state::require_credential(runtime)
    }
}

pub(super) fn require_preparation(runtime: &MemoryRuntime) -> crate::Result<()> {
    if runtime.installation_ready && runtime.prepared_install.is_some() {
        return Ok(());
    }
    state::require_credential(runtime)
}
