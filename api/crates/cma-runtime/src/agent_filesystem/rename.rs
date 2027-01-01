use super::{check_scope, identity, io_error, rejected, root};
use crate::{config::RuntimeConfig, failure::Result};
use cma_runtime::filesystem_rules::descriptor_rename_source;
use cma_runtime_wire::agent_filesystem::{AgentFileRenameReceipt, AgentFileRenameRequest};

use super::io::{parent, rename_noreplace, stat};

#[allow(clippy::useless_conversion)] // libc mode and link-count widths vary by platform.
// formal: core — Apply the checked source identity and regular single-link rule before the descriptor-relative no-replace rename. | filesystem_rules::descriptor_rename_source
pub(crate) fn rename(
    config: &RuntimeConfig,
    request: AgentFileRenameRequest,
) -> Result<AgentFileRenameReceipt> {
    identity(
        config,
        &request.sandbox_id,
        request.runtime_generation,
        &request.boot_id,
    )?;
    if !request.valid_paths() {
        return Err(rejected("filesystem rename paths are invalid"));
    }
    for path in [&request.path, &request.new_path] {
        check_scope(
            config,
            request.owner_access,
            &request.protected_paths,
            path,
            true,
        )?;
    }
    let root = root(config)?;
    let (directory, name) = parent(&root, &request.path, false)?;
    let new_name = request.new_path.rsplit('/').next().unwrap_or_default();
    let source = stat(&directory, &name)?;
    if !descriptor_rename_source(
        source.st_mode.into(),
        source.st_nlink.into(),
        libc::S_IFMT.into(),
        libc::S_IFREG.into(),
    ) {
        return Err(rejected("path is not a single-link regular file"));
    }
    super::existing_file::check_parent_binding(&root, &request.path, &directory)?;
    rename_noreplace(&directory, &name, new_name)?;
    directory.sync_all().map_err(io_error)?;
    Ok(AgentFileRenameReceipt {
        path: request.path,
        new_path: request.new_path,
    })
}
