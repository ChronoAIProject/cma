verus! {

pub open spec fn creation_worktree_rule(
    current: &WorktreeId, recoveries: Seq<AgentWorktreeRecovery>, result: &WorktreeId,
) -> bool {
    result.0@ == if recoveries.len() == 0 {
        current.0@
    } else {
        recoveries[0].original_worktree.id.0@
    }
}

}
