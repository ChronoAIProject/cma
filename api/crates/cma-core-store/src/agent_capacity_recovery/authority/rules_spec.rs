verus! {

pub open spec fn recovery_lineage_rule<A, W, T>(
    agent: Option<A>,
    workspace: Option<W>,
    worktree: Option<T>,
    whole: Option<(A, W, T)>,
) -> bool {
    match whole {
        Some((a, w, t)) => agent == Some(a) && workspace == Some(w) && worktree == Some(t),
        None => agent is None || workspace is None || worktree is None,
    }
}

#[verifier::prophetic]
pub open spec fn recovery_policy_rule<'a, P, F: Fn(&'a P, &'a P) -> bool>(
    current: Option<&'a P>,
    granted: Option<&'a P>,
    same: F,
    unchanged: bool,
) -> bool {
    match (current, granted) {
        (Some(current), Some(granted)) => same.ensures((current, granted), unchanged),
        (None, None) => unchanged,
        _ => !unchanged,
    }
}

#[verifier::prophetic]
pub open spec fn recovery_access_rule<'a, S, L, H, A, B, D>(
    current: Access<'a, S, L, H>,
    granted: Access<'a, S, L, H>,
    scope: A,
    lineage: B,
    shares: D,
    unchanged: bool,
) -> bool
where
    A: Fn(&'a S, &'a S) -> bool,
    B: Fn(&'a L, &'a L) -> bool,
    D: Fn(&'a H, &'a H) -> bool,
{
    if unchanged {
        &&& scope.ensures((current.scope, granted.scope), true)
        &&& lineage.ensures((current.lineage, granted.lineage), true)
        &&& shares.ensures((current.shares, granted.shares), true)
    } else {
        ||| scope.ensures((current.scope, granted.scope), false)
        ||| lineage.ensures((current.lineage, granted.lineage), false)
        ||| shares.ensures((current.shares, granted.shares), false)
    }
}

} // verus!
