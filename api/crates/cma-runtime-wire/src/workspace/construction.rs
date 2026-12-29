use super::{
    WorkspaceRemoveRequest, WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource, WorktreeRef,
    WorktreeRequest,
};
use crate::{
    DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES, DEFAULT_COMMAND_TIMEOUT_SECONDS,
    DEFAULT_TOTAL_TIMEOUT_SECONDS,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("construction_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SetupLimits {
    Default,
    Bounded(u64, u32),
    Configured(u64, u64, u32),
}

// Rule — Preserve the supplied WorkspaceRequest identity and execution fields before hashing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_fields_rule(operation_id, workspace_id, name, source, depth, result)))]
pub fn workspace_fields(
    operation_id: String,
    workspace_id: String,
    name: String,
    source: WorkspaceSource,
    depth: Option<u32>,
) -> WorkspaceRequest {
    WorkspaceRequest {
        operation_id,
        request_sha256: String::new(),
        workspace_id,
        name,
        source,
        clone_depth: match depth {
            Some(value) => value,
            None => 50,
        },
        repository_connection_id: None,
    }
}

// Rule — Store the supplied digest without modifying execution or identity fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures seal_workspace_rule(request, digest, result)))]
pub fn seal_workspace(mut request: WorkspaceRequest, digest: String) -> WorkspaceRequest {
    request.request_sha256 = digest;
    request
}

// Rule — Match the stored digest text against the digest of the current execution fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == matches_workspace_rule(request, digest@)))]
pub fn matches_workspace(request: &WorkspaceRequest, digest: &str) -> bool {
    request.request_sha256.as_str() == digest
}

// Rule — Preserve the supplied WorkspaceSetupRequest identity and execution fields before hashing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_fields_rule(operation_id, workspace_id, name, commands, limits, result)))]
pub fn setup_fields(
    operation_id: String,
    workspace_id: String,
    name: String,
    commands: Vec<String>,
    limits: SetupLimits,
) -> WorkspaceSetupRequest {
    let (timeout, total, output) = match limits {
        SetupLimits::Default => (
            DEFAULT_COMMAND_TIMEOUT_SECONDS,
            DEFAULT_TOTAL_TIMEOUT_SECONDS,
            DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
        ),
        SetupLimits::Bounded(timeout, output) => (timeout, DEFAULT_TOTAL_TIMEOUT_SECONDS, output),
        SetupLimits::Configured(timeout, total, output) => (timeout, total, output),
    };
    WorkspaceSetupRequest {
        operation_id,
        request_sha256: String::new(),
        workspace_id,
        name,
        commands,
        timeout_seconds: timeout,
        total_timeout_seconds: total,
        output_limit_bytes: output,
    }
}

// Rule — Store the supplied digest without modifying execution or identity fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures seal_setup_rule(request, digest, result)))]
pub fn seal_setup(mut request: WorkspaceSetupRequest, digest: String) -> WorkspaceSetupRequest {
    request.request_sha256 = digest;
    request
}

// Rule — Match the stored digest text against the digest of the current execution fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == matches_setup_rule(request, digest@)))]
pub fn matches_setup(request: &WorkspaceSetupRequest, digest: &str) -> bool {
    request.request_sha256.as_str() == digest
}

// Rule — Preserve the supplied WorkspaceRemoveRequest identity and execution fields before hashing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures remove_fields_rule(operation_id, workspace_id, name, result)))]
pub fn remove_fields(
    operation_id: String,
    workspace_id: String,
    name: String,
) -> WorkspaceRemoveRequest {
    WorkspaceRemoveRequest {
        operation_id,
        request_sha256: String::new(),
        workspace_id,
        name,
    }
}

// Rule — Store the supplied digest without modifying execution or identity fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures seal_remove_rule(request, digest, result)))]
pub fn seal_remove(mut request: WorkspaceRemoveRequest, digest: String) -> WorkspaceRemoveRequest {
    request.request_sha256 = digest;
    request
}

// Rule — Match the stored digest text against the digest of the current execution fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == matches_remove_rule(request, digest@)))]
pub fn matches_remove(request: &WorkspaceRemoveRequest, digest: &str) -> bool {
    request.request_sha256.as_str() == digest
}

// Rule — Preserve the supplied WorktreeRequest identity and execution fields before hashing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures add_worktree_fields_rule(operation_id, workspace, name, base, result)))]
pub fn add_worktree_fields(
    operation_id: String,
    workspace: String,
    name: String,
    base: String,
) -> WorktreeRequest {
    WorktreeRequest {
        operation_id,
        request_sha256: String::new(),
        workspace,
        name,
        base,
    }
}

// Rule — Store the supplied digest without modifying execution or identity fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures seal_add_worktree_rule(request, digest, result)))]
pub fn seal_add_worktree(mut request: WorktreeRequest, digest: String) -> WorktreeRequest {
    request.request_sha256 = digest;
    request
}

// Rule — Match the stored digest text against the digest of the current execution fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == matches_add_worktree_rule(request, digest@)))]
pub fn matches_add_worktree(request: &WorktreeRequest, digest: &str) -> bool {
    request.request_sha256.as_str() == digest
}

// Rule — Preserve the supplied WorktreeRef identity and execution fields before hashing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures remove_worktree_fields_rule(operation_id, workspace, name, result)))]
pub fn remove_worktree_fields(
    operation_id: String,
    workspace: String,
    name: String,
) -> WorktreeRef {
    WorktreeRef {
        operation_id,
        request_sha256: String::new(),
        workspace,
        name,
    }
}

// Rule — Store the supplied digest without modifying execution or identity fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures seal_remove_worktree_rule(request, digest, result)))]
pub fn seal_remove_worktree(mut request: WorktreeRef, digest: String) -> WorktreeRef {
    request.request_sha256 = digest;
    request
}

// Rule — Match the stored digest text against the digest of the current execution fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == matches_remove_worktree_rule(request, digest@)))]
pub fn matches_remove_worktree(request: &WorktreeRef, digest: &str) -> bool {
    request.request_sha256.as_str() == digest
}

// Rule — Substitute only the optional connection value, retaining all execution and identity fields before rehashing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bind_connection_rule(request, connection, result)))]
pub fn bind_connection(
    mut request: WorkspaceRequest,
    connection: Option<String>,
) -> WorkspaceRequest {
    request.repository_connection_id = connection;
    request
}
