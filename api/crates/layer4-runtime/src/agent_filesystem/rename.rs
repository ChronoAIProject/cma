use super::{check_scope, identity, io_error, rejected, root};
use crate::{config::RuntimeConfig, failure::Result};
use cma_runtime_wire::agent_filesystem::{AgentFileRenameReceipt, AgentFileRenameRequest};

use super::io::{parent, rename_noreplace, stat};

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
    if source.st_mode & libc::S_IFMT != libc::S_IFREG || source.st_nlink != 1 {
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
