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

pub open spec fn qualified_child_delete_path_result(
    settlement: ChildDeleteState,
    agent: &str,
    worktree: Option<ChildWorktree<'_>>,
    operation_is_null: Option<bool>,
    settled_marker: bool,
    finality_marker: bool,
    result: ChildDeletePath,
) -> bool {
    if cma_operation_runner::removal::settled_child_result(settlement, true) {
        child_delete_path_rule(agent, worktree, operation_is_null, settled_marker, finality_marker, result)
    } else {
        result is Refuse
    }
}

#[verifier::prophetic]
pub open spec fn child_evidence_answers<F: FnOnce(ChildDeletePath) -> bool>(route: ChildDeletePath, read: F) -> bool {
    !(route is Refuse) ==> crate::rules::answers_one_result_to(read, route)
}

#[verifier::prophetic]
pub open spec fn child_evidence_result<F: FnOnce(ChildDeletePath) -> bool>(route: ChildDeletePath, read: F, result: bool) -> bool {
    if route is Refuse { !result } else { read.ensures((route,), result) }
}

}
