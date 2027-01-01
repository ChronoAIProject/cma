use vstd::string::StringSliceAdditionalSpecFns;
use crate::execution::provisioning_execution_bounds;
use crate::profiles::rules::workspace_name_rule;
use crate::sandbox_origin::valid_origin_text_rule;
use crate::status::{transition_refusal, workspace_edge, workspace_label};

verus! {

pub open spec fn workspace_path_rule(path: &str, name: &str, own: bool) -> bool {
    own <==> path.spec_bytes() == SANDBOX_HOME.spec_bytes() + name.spec_bytes()
}

pub open spec fn workspace_origin_rule(
    execution: Option<ProvisioningExecution>, origin: Option<&str>, result: Result<(), SandboxModelError>,
) -> bool {
    result == if execution is Some && !provisioning_execution_bounds(execution->0) {
        Err(SandboxModelError::InvalidValue { field: "provisioning.execution" })
    } else if origin is Some && !valid_origin_text_rule(origin->0@, true) {
        Err(SandboxModelError::InvalidValue { field: "workspace.origin" })
    } else {
        Ok(())
    }
}

pub open spec fn workspace_accepted_rule(
    parent: WorkspaceParent<'_>, space: WorkspaceForm<'_>, asked: SandboxStatus, result: Result<(), SandboxModelError>,
) -> bool {
    if parent.sandbox@ != space.sandbox@ || parent.owner@ != space.owner@ {
        result == Err::<(), _>(SandboxModelError::Prerequisite { resource: "workspace", detail: "sandbox lineage does not match" })
    } else if parent.status != asked {
        result == Err::<(), _>(SandboxModelError::Prerequisite { resource: "workspace", detail: "sandbox is not active" })
    } else if !workspace_name_rule(space.name.spec_bytes(), true) {
        result == Err::<(), _>(SandboxModelError::InvalidValue { field: "workspace.name" })
    } else if !workspace_origin_rule(space.execution, space.origin, Ok(())) {
        result is Err && workspace_origin_rule(space.execution, space.origin, result)
    } else if !workspace_path_rule(space.path, space.name, true) || space.revision == 0 {
        result == Err::<(), _>(SandboxModelError::InvalidValue { field: "workspace.path" })
    } else if space.next_fence == 0 || space.next_worktree_number == 0 {
        result == Err::<(), _>(SandboxModelError::InvalidValue { field: "workspace.work" })
    } else {
        result == Ok::<(), SandboxModelError>(())
    }
}

pub open spec fn workspace_step_rule<Failure>(
    status: WorkspaceStatus, revision: u64, commit: Option<&str>, next: WorkspaceStatus, failure: Option<&Failure>,
    result: Result<WorkspaceStep, SandboxModelError>,
) -> bool {
    if (next is Failed) != (failure is Some) {
        result == Err::<WorkspaceStep, _>(SandboxModelError::InvalidValue { field: "workspace.failed" })
    } else if !workspace_edge(status, next) {
        result is Err && transition_refusal(result->Err_0, "workspace", workspace_label(status), workspace_label(next))
    } else if next is Ready && commit is None {
        result == Err::<WorkspaceStep, _>(SandboxModelError::InvalidValue { field: "workspace.resolved_commit" })
    } else if revision == u64::MAX {
        result == Err::<WorkspaceStep, _>(SandboxModelError::InvalidValue { field: "workspace.revision" })
    } else {
        result == Ok::<_, SandboxModelError>(WorkspaceStep {
            status: next,
            revision: (revision + 1) as u64,
            ready: next is Ready,
            removed: next is Removed,
        })
    }
}

} // verus!
