use cma_core_store::sandbox_storage::reopen_source::rules::*;
use vstd::prelude::*;

verus! {
    pub fn only_the_own_creation_row_is_exact(workspace: &str, worktree: &str, other: &str)
        requires other@ != workspace@, other@ != worktree@,
    {
        let exact = reopen_lineage(Some(Some((workspace, worktree))), workspace, worktree);
        let missing = reopen_lineage(None, workspace, worktree);
        let no_creation = reopen_lineage(Some(None), workspace, worktree);
        let moved = reopen_lineage(Some(Some((other, worktree))), workspace, worktree);
        let foreign = reopen_lineage(Some(Some((workspace, other))), workspace, worktree);
        let ghost refused = no_creation is Differs && moved is Differs && foreign is Differs;
        assert(exact is Exact && missing is Missing && refused); // checks reopen_lineage_rule with reopen_source_client::only_the_own_creation_row_is_exact in reopen_source::a_reopen_needs_the_exact_creation_row
    }
}
