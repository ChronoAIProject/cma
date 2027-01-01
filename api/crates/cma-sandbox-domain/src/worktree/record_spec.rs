use vstd::string::StringSliceAdditionalSpecFns;
use cma_types::resource_access::has_non_whitespace;
use super::naming::{worktree_branch_rule, worktree_number_rule};

verus! {

pub open spec fn rest_after(bytes: Seq<u8>, prefix: Seq<u8>, rest: Option<&[u8]>) -> bool {
    match rest {
        Some(rest) => prefix.is_prefix_of(bytes) && rest@ == bytes.skip(prefix.len() as int) && bytes == prefix + rest@,
        None => !prefix.is_prefix_of(bytes),
    }
}

pub open spec fn worktree_path_rule(path: &str, workspace: &str, name: &str, own: bool) -> bool {
    own <==> path.spec_bytes() == SANDBOX_HOME.spec_bytes() + workspace.spec_bytes() + "/.worktrees/".spec_bytes() + name.spec_bytes()
}

pub open spec fn worktree_lineage(parent: WorktreeParent<'_>, tree: WorktreeForm<'_>) -> bool {
    &&& parent.workspace@ == tree.workspace@
    &&& parent.sandbox@ == tree.sandbox@
    &&& parent.owner@ == tree.owner@
}

pub open spec fn worktree_well_formed(workspace: &str, tree: WorktreeForm<'_>) -> bool {
    &&& worktree_number_rule(tree.name, true)
    &&& worktree_path_rule(tree.path, workspace, tree.name, true)
    &&& worktree_branch_rule(tree.branch, tree.name, true)
    &&& has_non_whitespace(tree.base_commit@)
    &&& tree.revision > 0
}

pub open spec fn worktree_accepted_rule(parent: WorktreeParent<'_>, tree: WorktreeForm<'_>, result: Result<(), SandboxModelError>) -> bool {
    result == if !worktree_lineage(parent, tree) {
        Err(SandboxModelError::Prerequisite { resource: "worktree", detail: "workspace lineage does not match" })
    } else if !(parent.status is Ready) {
        Err(SandboxModelError::Prerequisite { resource: "worktree", detail: "workspace is not ready" })
    } else if !worktree_well_formed(parent.name, tree) {
        Err(SandboxModelError::InvalidValue { field: "worktree" })
    } else {
        Ok(())
    }
}

} // verus!
