use cma_sandbox_domain::execution::*;
use cma_sandbox_domain::profiles::rules::workspace_name_rule;
use cma_sandbox_domain::sandbox_origin::valid_origin_text_rule;
use cma_sandbox_domain::status::*;
use cma_sandbox_domain::workspace::record::*;
use cma_sandbox_domain::worktree::SANDBOX_HOME;
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_workspace_path(path: &str, name: &str, other: &str)
    requires path.spec_bytes() == SANDBOX_HOME.spec_bytes() + name.spec_bytes(), other.spec_bytes() != path.spec_bytes(),
{
    let own = is_workspace_path(path, name);
    let foreign = is_workspace_path(other, name);
    let ghost exact = own && !foreign;
    assert(exact); // checks workspace_path_rule with workspace_record_client::check_workspace_path in workspace_record::a_workspace_lies_in_the_home
}

pub fn check_workspace_origin(limits: ProvisioningExecution, blank: &str)
    requires provisioning_execution_bounds(limits), valid_origin_text_rule(blank@, false),
{
    let manual = workspace_origin_accepted(Some(limits), None);
    let unnamed = workspace_origin_accepted(Some(limits), Some(blank));
    let both = workspace_origin_accepted(Some(ProvisioningExecution { clone_depth: 0, ..limits }), Some(blank));
    let ghost exact = manual is Ok && unnamed == Err::<(), _>(SandboxModelError::InvalidValue { field: "workspace.origin" })
        && both == Err::<(), _>(SandboxModelError::InvalidValue { field: "provisioning.execution" });
    assert(exact); // checks workspace_origin_rule with workspace_record_client::check_workspace_origin in workspace_record::a_workspace_names_its_origin
}

pub fn check_workspace_accepted(parent: WorkspaceParent<'_>, space: WorkspaceForm<'_>)
    requires
        parent.sandbox@ == space.sandbox@, parent.owner@ == space.owner@, parent.status is Active,
        workspace_name_rule(space.name.spec_bytes(), true), space.execution is None, space.origin is None,
        workspace_path_rule(space.path, space.name, true), space.revision > 0, space.next_fence > 0, space.next_worktree_number > 0,
{
    let whole = workspace_accepted(parent, space, SandboxStatus::Active);
    let paused = workspace_accepted(parent, WorkspaceForm { revision: 0, ..space }, SandboxStatus::Paused);
    let first = workspace_accepted(parent, WorkspaceForm { revision: 0, next_fence: 0, ..space }, SandboxStatus::Active);
    let counter = workspace_accepted(parent, WorkspaceForm { next_worktree_number: 0, ..space }, SandboxStatus::Active);
    let ghost exact = whole is Ok
        && paused == Err::<(), _>(SandboxModelError::Prerequisite { resource: "workspace", detail: "sandbox is not active" })
        && first == Err::<(), _>(SandboxModelError::InvalidValue { field: "workspace.path" })
        && counter == Err::<(), _>(SandboxModelError::InvalidValue { field: "workspace.work" });
    assert(exact); // checks workspace_accepted_rule with workspace_record_client::check_workspace_accepted in workspace_record::a_workspace_belongs_to_a_sandbox_in_the_asked_status
}

pub fn check_workspace_step(commit: &str, failure: &u8) {
    let ready = workspace_step::<u8>(WorkspaceStatus::Preparing, 4, Some(commit), WorkspaceStatus::Ready, None);
    let bare = workspace_step::<u8>(WorkspaceStatus::Preparing, u64::MAX, None, WorkspaceStatus::Ready, None);
    let silent = workspace_step::<u8>(WorkspaceStatus::Removed, 4, None, WorkspaceStatus::Failed, None);
    let failed = workspace_step(WorkspaceStatus::Removing, 4, None, WorkspaceStatus::Failed, Some(failure));
    let last = workspace_step::<u8>(WorkspaceStatus::Removing, u64::MAX, None, WorkspaceStatus::Removed, None);
    let ghost exact = ready == Ok::<_, SandboxModelError>(WorkspaceStep { status: WorkspaceStatus::Ready, revision: 5, ready: true, removed: false })
        && bare == Err::<WorkspaceStep, _>(SandboxModelError::InvalidValue { field: "workspace.resolved_commit" })
        && silent == Err::<WorkspaceStep, _>(SandboxModelError::InvalidValue { field: "workspace.failed" })
        && failed == Ok::<_, SandboxModelError>(WorkspaceStep { status: WorkspaceStatus::Failed, revision: 5, ready: false, removed: false })
        && last == Err::<WorkspaceStep, _>(SandboxModelError::InvalidValue { field: "workspace.revision" });
    assert(exact); // checks workspace_step_rule with workspace_record_client::check_workspace_step in workspace_record::a_status_change_writes_one_revision
}

} // verus!
