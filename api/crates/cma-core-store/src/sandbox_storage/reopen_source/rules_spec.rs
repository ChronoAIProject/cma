verus! {
    /// The first row creates the Agent in exactly this Workspace and Worktree.
    pub open spec fn creates_exactly(created: Option<(&str, &str)>, workspace: &str, worktree: &str) -> bool {
        created is Some && (created->0).0@ == workspace@ && (created->0).1@ == worktree@
    }

    pub open spec fn reopen_lineage_rule(
        first: Option<Option<(&str, &str)>>, workspace: &str, worktree: &str, lineage: ReopenLineage,
    ) -> bool {
        match first {
            None => lineage is Missing,
            Some(created) => {
                &&& lineage is Exact ==> creates_exactly(created, workspace, worktree)
                &&& lineage is Differs ==> !creates_exactly(created, workspace, worktree)
                &&& !(lineage is Missing)
            },
        }
    }
}
