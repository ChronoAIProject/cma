verus! {

pub open spec fn complete_artifact_ancestry_result<A, W, T>(
    agent: Option<A>,
    workspace: Option<W>,
    worktree: Option<T>,
    result: Option<(A, W, T)>,
) -> bool {
    match result {
        Some((a, w, t)) => agent == Some(a) && workspace == Some(w) && worktree == Some(t),
        None => agent is None || workspace is None || worktree is None,
    }
}

}
