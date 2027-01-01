//! Rename a mounted Agent File under the original mutation fence.

use crate::file_rename_rules::{RenameRejection, file_rename_enabled, file_rename_rejection};
use cma_runtime_wire::AgentFileRenameReceipt;
use layer2_core::{
    AgentId, Caller,
    resource_access::CallerContext,
    sandbox::agent_filesystem::{
        AgentFileError, AgentFileService, FileRenameFault, remaining_rename_rejection,
    },
};

// formal: core — Authorize before observing the feature flag. Validate destination before source, then send and revalidate only a successful rename. | file_rename_rules::file_rename_enabled
pub async fn rename(
    service: &AgentFileService,
    caller: &Caller,
    context: Option<&CallerContext>,
    credential: Option<&str>,
    id: &AgentId,
    (path, new_path): (&str, &str),
) -> Result<AgentFileRenameReceipt, AgentFileError> {
    let authorized = service
        .authorize_rename(caller, context, credential, id)
        .await?;
    if !file_rename_enabled(service.file_rename_enabled()) {
        return Err(AgentFileError::RenameDisabled);
    }

    authorized.validate_destination(new_path)?;
    let request = authorized.prepare_source(path, new_path)?;
    if !request.valid_paths() {
        return Err(AgentFileError::Invalid);
    }

    request.send().await.map_err(rename_fault)
}

// formal: core — Preserve the exact rename rejection or return the lower effect error unchanged. | file_rename_rules::file_rename_rejection
fn rename_fault(error: FileRenameFault) -> AgentFileError {
    match error {
        FileRenameFault::File(error) => error,
        FileRenameFault::Rejected(detail) => match file_rename_rejection(detail.as_bytes()) {
            RenameRejection::NameTaken => AgentFileError::NameTaken,
            RenameRejection::DirectoryPermission => AgentFileError::RenamePermission,
            RenameRejection::Delegate => remaining_rename_rejection(detail),
        },
    }
}
