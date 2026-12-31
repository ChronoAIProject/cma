//! Decide whether an access decision still holds for what this transaction has read.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What one access decision covers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Access<'a, S, L, H> {
    pub scope: &'a S,
    pub lineage: &'a L,
    pub shares: &'a H,
}

// Rule — A recovery needs the Agent and both of its parents.
#[cfg_attr(verus_keep_ghost, verus_spec(whole => ensures recovery_lineage_rule(agent, workspace, worktree, whole)))]
pub fn whole_lineage<A, W, T>(
    agent: Option<A>,
    workspace: Option<W>,
    worktree: Option<T>,
) -> Option<(A, W, T)> {
    match (agent, workspace, worktree) {
        (Some(agent), Some(workspace), Some(worktree)) => Some((agent, workspace, worktree)),
        _ => None,
    }
}

// Rule — A policy is unchanged when it is absent on both sides or the same on both sides.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged =>
    requires
        forall |a: &'a P, b: &'a P| #[trigger] same.requires((a, b)),
        forall |a: &'a P, b: &'a P| crate::rules::single_answer(same, (a, b)),
    ensures recovery_policy_rule(current, granted, same, unchanged),
))]
pub fn policy_unchanged<'a, P, F: Fn(&'a P, &'a P) -> bool>(
    current: Option<&'a P>,
    granted: Option<&'a P>,
    same: F,
) -> bool {
    match (current, granted) {
        (Some(current), Some(granted)) => same(current, granted),
        (None, None) => true,
        _ => false,
    }
}

// Rule — A decision holds only for the same scope, the same lineage and the same shares.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged =>
    requires
        forall |a: &'a S, b: &'a S| #[trigger] scope.requires((a, b)),
        forall |a: &'a L, b: &'a L| #[trigger] lineage.requires((a, b)),
        forall |a: &'a H, b: &'a H| #[trigger] shares.requires((a, b)),
        forall |a: &'a S, b: &'a S| crate::rules::single_answer(scope, (a, b)),
        forall |a: &'a L, b: &'a L| crate::rules::single_answer(lineage, (a, b)),
        forall |a: &'a H, b: &'a H| crate::rules::single_answer(shares, (a, b)),
    ensures recovery_access_rule(current, granted, scope, lineage, shares, unchanged),
))]
pub fn access_unchanged<'a, S, L, H, A, B, D>(
    current: Access<'a, S, L, H>,
    granted: Access<'a, S, L, H>,
    scope: A,
    lineage: B,
    shares: D,
) -> bool
where
    A: Fn(&'a S, &'a S) -> bool,
    B: Fn(&'a L, &'a L) -> bool,
    D: Fn(&'a H, &'a H) -> bool,
{
    scope(current.scope, granted.scope)
        && lineage(current.lineage, granted.lineage)
        && shares(current.shares, granted.shares)
}
