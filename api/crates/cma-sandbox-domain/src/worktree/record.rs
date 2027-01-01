//! What a stored Worktree must fulfil beside its Workspace.
use cma_types::nonblank;

use super::naming::{has_worktree_number, is_worktree_branch};
use super::SANDBOX_HOME;
use crate::status::WorkspaceStatus;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_spec.rs");

/// The parts of a Workspace that its Worktrees are checked against.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct WorktreeParent<'a> {
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub name: &'a str,
    pub status: WorkspaceStatus,
}

/// The stored parts of a Worktree that its Workspace decides about.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct WorktreeForm<'a> {
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub branch: &'a str,
    pub base_commit: &'a str,
    pub revision: u64,
}

/// The bytes after a prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(rest => ensures rest_after(bytes@, prefix@, rest)))]
pub(crate) fn after<'a>(bytes: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    if !bytes.starts_with(prefix) {
        return None;
    }
    let rest = &bytes[prefix.len()..bytes.len()];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(rest@ =~= bytes@.skip(prefix@.len() as int));
        assert(bytes@ =~= bytes@.take(prefix@.len() as int) + rest@);
    }
    Some(rest)
}

// Rule — A Worktree lies in the `.worktrees` folder of its Workspace, under its own name.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures worktree_path_rule(path, workspace, name, own)))]
pub fn is_worktree_path(path: &str, workspace: &str, name: &str) -> bool {
    let bytes = path.as_bytes();
    let home = SANDBOX_HOME.as_bytes();
    let folder = "/.worktrees/".as_bytes();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let own = home@ + workspace.spec_bytes() + folder@ + name.spec_bytes();
        assert(own =~= home@ + (workspace.spec_bytes() + folder@ + name.spec_bytes()));
        assert(own.take(home@.len() as int) =~= home@);
        assert(own.skip(home@.len() as int) =~= workspace.spec_bytes() + folder@ + name.spec_bytes());
    }
    let Some(inside) = after(bytes, home) else {
        return false;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@.skip(home@.len() as int) =~= inside@);
        let own = workspace.spec_bytes() + folder@ + name.spec_bytes();
        assert(own.take(workspace.spec_bytes().len() as int) =~= workspace.spec_bytes());
        assert(own.skip(workspace.spec_bytes().len() as int) =~= folder@ + name.spec_bytes());
    }
    let Some(below) = after(inside, workspace.as_bytes()) else {
        return false;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(inside@.skip(workspace.spec_bytes().len() as int) =~= below@);
        let own = folder@ + name.spec_bytes();
        assert(own.take(folder@.len() as int) =~= folder@);
        assert(own.skip(folder@.len() as int) =~= name.spec_bytes());
    }
    let Some(last) = after(below, folder) else {
        return false;
    };
    let own = same_bytes(last, name.as_bytes());
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(below@.skip(folder@.len() as int) =~= last@);
        assert(home@ + workspace.spec_bytes() + folder@ + last@ =~= home@ + (workspace.spec_bytes() + (folder@ + last@)));
    }
    own
}

/// Whether both byte texts are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == (left@ == right@)))]
pub(crate) fn same_bytes(left: &[u8], right: &[u8]) -> bool {
    let same = left.len() == right.len() && left.starts_with(right);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if left@.len() == right@.len() {
            assert(left@.take(right@.len() as int) =~= left@);
            assert(right@.is_prefix_of(left@) == (left@ =~= right@));
        }
    }
    same
}

// Rule — A Worktree belongs to its Workspace, and the Workspace is ready. Then its number, its path, its branch, its base commit and its revision are checked together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_accepted_rule(parent, tree, result)))]
pub fn worktree_accepted(
    parent: WorktreeParent<'_>,
    tree: WorktreeForm<'_>,
) -> Result<(), SandboxModelError> {
    if parent.workspace != tree.workspace
        || parent.sandbox != tree.sandbox
        || parent.owner != tree.owner
    {
        return Err(SandboxModelError::Prerequisite {
            resource: "worktree",
            detail: "workspace lineage does not match",
        });
    }
    if !matches!(parent.status, WorkspaceStatus::Ready) {
        return Err(SandboxModelError::Prerequisite {
            resource: "worktree",
            detail: "workspace is not ready",
        });
    }
    if !has_worktree_number(tree.name)
        || !is_worktree_path(tree.path, parent.name, tree.name)
        || !is_worktree_branch(tree.branch, tree.name)
        || !nonblank(tree.base_commit)
        || tree.revision == 0
    {
        return Err(SandboxModelError::InvalidValue { field: "worktree" });
    }
    Ok(())
}
