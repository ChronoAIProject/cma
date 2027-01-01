verus! {

pub open spec fn child_delete_path_rule(
    agent: &str, worktree: Option<ChildWorktree<'_>>, operation_is_null: Option<bool>,
    settled_marker: bool, finality_marker: bool, result: ChildDeletePath,
) -> bool {
    let removed_backlink = worktree matches Some(tree) && tree.removed
        && (tree.agent matches Some(backlink) && backlink@ == agent@);
    let historical = operation_is_null != Some(false) && !settled_marker && !finality_marker;
    &&& (result is Refuse <==> !removed_backlink)
    &&& (result is Historical <==> removed_backlink && historical)
    &&& (result is Numbered <==> removed_backlink && !historical)
}

pub open spec fn historical_child_delete_rule(
    deleted_at: Option<u64>, pending: Option<Option<bool>>, result: bool,
) -> bool {
    result <==> (deleted_at is Some && (pending is None || pending == Some(Some(false))))
}

}
