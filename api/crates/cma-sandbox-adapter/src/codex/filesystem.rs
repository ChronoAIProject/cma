//! Codex-specific credential custody added at the trusted adapter boundary.

use cma_runtime_wire::agent_filesystem::{
    AgentFileDeleteRequest, AgentFileListRequest, AgentFileReadRequest, AgentFileRenameRequest,
    AgentFileWriteRequest,
};

use super::filesystem_policy::protect_provider_credentials;

// formal: core — Copy the original list request and protect the provider credential paths. | codex::filesystem_policy::protect_provider_credentials
pub fn protected_list(request: &AgentFileListRequest) -> AgentFileListRequest {
    let mut request = request.clone();
    protect_provider_credentials(request.owner_access, &mut request.protected_paths);
    request
}

// formal: core — Copy the original read request and protect the provider credential paths. | codex::filesystem_policy::protect_provider_credentials
pub fn protected_read(request: &AgentFileReadRequest) -> AgentFileReadRequest {
    let mut request = request.clone();
    protect_provider_credentials(request.owner_access, &mut request.protected_paths);
    request
}

// formal: core — Copy the original write request and protect the provider credential paths. | codex::filesystem_policy::protect_provider_credentials
pub fn protected_write(request: &AgentFileWriteRequest) -> AgentFileWriteRequest {
    let mut request = request.clone();
    protect_provider_credentials(request.owner_access, &mut request.protected_paths);
    request
}

// formal: core — Copy the original rename request and protect the provider credential paths. | codex::filesystem_policy::protect_provider_credentials
pub fn protected_rename(request: &AgentFileRenameRequest) -> AgentFileRenameRequest {
    let mut request = request.clone();
    protect_provider_credentials(request.owner_access, &mut request.protected_paths);
    request
}

// formal: core — Copy the original delete request and protect the provider credential paths. | codex::filesystem_policy::protect_provider_credentials
pub fn protected_delete(request: &AgentFileDeleteRequest) -> AgentFileDeleteRequest {
    let mut request = request.clone();
    protect_provider_credentials(request.owner_access, &mut request.protected_paths);
    request
}
