//! Shared startup parent and optional record evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_parents_spec.rs");

/// Rule — Compare only the supplied pair of present records. Two absent records match; one absent record does not.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires ready_comparison_bound(expected, observed, compare),
    ensures ready_record_equality_result(expected, observed, compare, result),
))]
pub fn ready_record_equal<T, F: FnOnce(T, T) -> bool>(
    expected: Option<T>,
    observed: Option<T>,
    compare: F,
) -> bool {
    match (expected, observed) {
        (Some(expected), Some(observed)) => compare(expected, observed),
        (None, None) => true,
        _ => false,
    }
}

/// The parent identities and retained records read in the claim and production snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StartupParents<'a, R, H> {
    pub sandbox: &'a str,
    pub sandbox_created_at: &'a str,
    pub runtime: Option<R>,
    pub home: Option<H>,
    pub generation_high_water: u64,
    pub workspace: &'a str,
    pub workspace_name: &'a str,
    pub workspace_created_at: &'a str,
    pub sandbox_fence: Option<u64>,
    pub workspace_fence: Option<u64>,
    pub commit: Option<&'a str>,
}

/// Failure lineage checks parent identity. Ready also requires the original checkout.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StartupParentScope {
    Identity,
    Checkout,
}

// Rule — Require the complete parent identity, the original Runtime and Home, and both fences. Ready also checks the exact resolved commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires ready_comparison_bound(current.runtime, claimed.runtime, same_runtime),
        ready_comparison_bound(current.home, claimed.home, same_home),
    ensures startup_parents_match_result(current, claimed, scope, same_runtime, same_home, result),
))]
pub fn startup_parents_match<R, H, RuntimeEq, HomeEq>(
    current: StartupParents<'_, R, H>,
    claimed: StartupParents<'_, R, H>,
    scope: StartupParentScope,
    same_runtime: RuntimeEq,
    same_home: HomeEq,
) -> bool
where
    RuntimeEq: FnOnce(R, R) -> bool,
    HomeEq: FnOnce(H, H) -> bool,
{
    current.sandbox == claimed.sandbox
        && current.sandbox_created_at == claimed.sandbox_created_at
        && current.runtime.is_some()
        && ready_record_equal(current.runtime, claimed.runtime, same_runtime)
        && match (current.home, claimed.home) {
            (Some(current), Some(claimed)) => same_home(current, claimed),
            (None, None) => true,
            _ => false,
        }
        && current.generation_high_water == claimed.generation_high_water
        && current.workspace == claimed.workspace
        && current.workspace_name == claimed.workspace_name
        && current.workspace_created_at == claimed.workspace_created_at
        && current.sandbox_fence == claimed.sandbox_fence
        && current.workspace_fence == claimed.workspace_fence
        && (matches!(scope, StartupParentScope::Identity)
            || match (current.commit, claimed.commit) {
                (Some(current), Some(claimed)) => current == claimed,
                (None, None) => true,
                _ => false,
            })
}
