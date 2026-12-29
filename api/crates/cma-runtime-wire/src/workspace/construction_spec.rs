verus! {
pub open spec fn setup_limits_rule(limits: SetupLimits, timeout: u64, total: u64, output: u32) -> bool {
    match limits {
        SetupLimits::Default => timeout == 600 && total == 1800 && output == 32768,
        SetupLimits::Bounded(t, o) => timeout == t && total == 1800 && output == o,
        SetupLimits::Configured(t, a, o) => timeout == t && total == a && output == o,
    }
}

pub open spec fn workspace_same_fields(old: WorkspaceRequest, new: WorkspaceRequest) -> bool { new.workspace_id == old.workspace_id && new.name == old.name && new.source == old.source && new.clone_depth == old.clone_depth && new.repository_connection_id == old.repository_connection_id && new.operation_id == old.operation_id }

pub open spec fn setup_same_fields(old: WorkspaceSetupRequest, new: WorkspaceSetupRequest) -> bool { new.workspace_id == old.workspace_id && new.name == old.name && new.commands == old.commands && new.timeout_seconds == old.timeout_seconds && new.total_timeout_seconds == old.total_timeout_seconds && new.output_limit_bytes == old.output_limit_bytes && new.operation_id == old.operation_id }

pub open spec fn remove_same_fields(old: WorkspaceRemoveRequest, new: WorkspaceRemoveRequest) -> bool { new.workspace_id == old.workspace_id && new.name == old.name && new.operation_id == old.operation_id }

pub open spec fn add_worktree_same_fields(old: WorktreeRequest, new: WorktreeRequest) -> bool { new.workspace == old.workspace && new.name == old.name && new.base == old.base && new.operation_id == old.operation_id }

pub open spec fn remove_worktree_same_fields(old: WorktreeRef, new: WorktreeRef) -> bool { new.workspace == old.workspace && new.name == old.name && new.operation_id == old.operation_id }

pub open spec fn workspace_fields_rule(operation_id: String, workspace_id: String, name: String, source: WorkspaceSource, depth: Option<u32>, result: WorkspaceRequest) -> bool {
    &&& result.operation_id@ == operation_id@
    &&& result.request_sha256@.len() == 0
    &&& result.workspace_id@ == workspace_id@
    &&& result.name@ == name@
    &&& result.source == source
    &&& result.clone_depth == match depth { Some(value) => value, None => 50 }
    &&& result.repository_connection_id is None
}
pub open spec fn seal_workspace_rule(old: WorkspaceRequest, digest: String, result: WorkspaceRequest) -> bool { result.request_sha256@ == digest@ && workspace_same_fields(old, result) }
pub open spec fn matches_workspace_rule(request: &WorkspaceRequest, digest: Seq<char>) -> bool { request.request_sha256@ == digest }
pub open spec fn setup_fields_rule(operation_id: String, workspace_id: String, name: String, commands: Vec<String>, limits: SetupLimits, result: WorkspaceSetupRequest) -> bool {
    &&& result.operation_id@ == operation_id@
    &&& result.request_sha256@.len() == 0
    &&& result.workspace_id@ == workspace_id@
    &&& result.name@ == name@
    &&& result.commands@ == commands@
    &&& setup_limits_rule(limits, result.timeout_seconds, result.total_timeout_seconds, result.output_limit_bytes)
}
pub open spec fn seal_setup_rule(old: WorkspaceSetupRequest, digest: String, result: WorkspaceSetupRequest) -> bool { result.request_sha256@ == digest@ && setup_same_fields(old, result) }
pub open spec fn matches_setup_rule(request: &WorkspaceSetupRequest, digest: Seq<char>) -> bool { request.request_sha256@ == digest }
pub open spec fn remove_fields_rule(operation_id: String, workspace_id: String, name: String, result: WorkspaceRemoveRequest) -> bool {
    &&& result.operation_id@ == operation_id@
    &&& result.request_sha256@.len() == 0
    &&& result.workspace_id@ == workspace_id@
    &&& result.name@ == name@
}
pub open spec fn seal_remove_rule(old: WorkspaceRemoveRequest, digest: String, result: WorkspaceRemoveRequest) -> bool { result.request_sha256@ == digest@ && remove_same_fields(old, result) }
pub open spec fn matches_remove_rule(request: &WorkspaceRemoveRequest, digest: Seq<char>) -> bool { request.request_sha256@ == digest }
pub open spec fn add_worktree_fields_rule(operation_id: String, workspace: String, name: String, base: String, result: WorktreeRequest) -> bool {
    &&& result.operation_id@ == operation_id@
    &&& result.request_sha256@.len() == 0
    &&& result.workspace@ == workspace@
    &&& result.name@ == name@
    &&& result.base@ == base@
}
pub open spec fn seal_add_worktree_rule(old: WorktreeRequest, digest: String, result: WorktreeRequest) -> bool { result.request_sha256@ == digest@ && add_worktree_same_fields(old, result) }
pub open spec fn matches_add_worktree_rule(request: &WorktreeRequest, digest: Seq<char>) -> bool { request.request_sha256@ == digest }
pub open spec fn remove_worktree_fields_rule(operation_id: String, workspace: String, name: String, result: WorktreeRef) -> bool {
    &&& result.operation_id@ == operation_id@
    &&& result.request_sha256@.len() == 0
    &&& result.workspace@ == workspace@
    &&& result.name@ == name@
}
pub open spec fn seal_remove_worktree_rule(old: WorktreeRef, digest: String, result: WorktreeRef) -> bool { result.request_sha256@ == digest@ && remove_worktree_same_fields(old, result) }
pub open spec fn matches_remove_worktree_rule(request: &WorktreeRef, digest: Seq<char>) -> bool { request.request_sha256@ == digest }
pub open spec fn bind_connection_rule(request: WorkspaceRequest, connection: Option<String>, result: WorkspaceRequest) -> bool {
    &&& result.repository_connection_id == connection
    &&& result.operation_id == request.operation_id
    &&& result.request_sha256 == request.request_sha256
    &&& result.workspace_id == request.workspace_id
    &&& result.name == request.name
    &&& result.source == request.source
    &&& result.clone_depth == request.clone_depth
}
}
