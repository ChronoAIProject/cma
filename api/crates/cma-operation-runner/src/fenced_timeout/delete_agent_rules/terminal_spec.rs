verus! {

pub open spec fn delete_worktree_publication_result(
    status: WorktreeStatus,
    revision: u64,
    result: DeleteWorktreePublication,
) -> bool {
    &&& (result is AlreadyRemoved <==> status is Removed)
    &&& (result is RevisionExhausted <==> !(status is Removed) && revision == u64::MAX)
    &&& (result matches DeleteWorktreePublication::Remove { revision: next } ==>
        !(status is Removed) && next as int == revision as int + 1)
}

}
