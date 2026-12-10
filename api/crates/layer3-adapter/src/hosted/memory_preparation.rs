use super::state::require_credential;
use super::MemoryRuntime;

pub(super) fn require_workspace_initialization(
    runtime: &MemoryRuntime,
    request: &crate::wire::v4::InitializeWorkspacePayload,
) -> crate::Result<()> {
    let prepared_workspace = request.workspace.name == "workspace"
        && request.workspace.source == crate::WorkspaceSource::Init
        && request.workspace.repository_connection_id.is_none()
        && request.setup.commands.is_empty();
    if prepared_workspace {
        require_preparation(runtime)
    } else {
        require_credential(runtime)
    }
}

pub(super) fn require_preparation(runtime: &MemoryRuntime) -> crate::Result<()> {
    if runtime.installation_ready && runtime.prepared_install.is_some() {
        return Ok(());
    }
    require_credential(runtime)
}
