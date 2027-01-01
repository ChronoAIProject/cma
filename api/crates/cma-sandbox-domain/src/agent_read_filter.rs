//! Agent inventory and retained observation checks.

use crate::status::AgentStatus;
use cma_types::{SandboxId, WorkspaceId};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_read_filter_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_list_filter_rule(
    sandbox, workspace, status, actual_sandbox, actual_workspace, actual_status, result
)))]
pub fn agent_list_filter(
    sandbox: Option<&SandboxId>,
    workspace: Option<&WorkspaceId>,
    status: Option<AgentStatus>,
    actual_sandbox: &SandboxId,
    actual_workspace: &WorkspaceId,
    actual_status: AgentStatus,
) -> bool {
    (match sandbox {
        Some(id) => id.as_str() == actual_sandbox.as_str(),
        None => true,
    }) && (match workspace {
        Some(id) => id.as_str() == actual_workspace.as_str(),
        None => true,
    }) && (match status {
        Some(expected) => expected as u8 == actual_status as u8,
        None => true,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_observations_empty_rule(
    working_directory, description, source, setup_preview, usage, task, result
)))]
pub fn agent_observations_empty<Source, Usage, Task>(
    working_directory: Option<&str>,
    description: Option<&str>,
    source: Option<&Source>,
    setup_preview: bool,
    usage: Option<&Usage>,
    task: Option<&Task>,
) -> bool {
    working_directory.is_none()
        && description.is_none()
        && source.is_none()
        && !setup_preview
        && usage.is_none()
        && task.is_none()
}
