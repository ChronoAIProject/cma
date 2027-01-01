//! Exact selection of retained Home preparation, provider route and scope.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_port_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomePreparationPlan<Receipt, Post> {
    Existing(Receipt),
    Create(Post),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomePreparationStep<Receipt, Post> {
    Return(Receipt),
    Poll(Post),
    Withhold,
}

// Rule — A completed receipt is returned; an unresolved Create may be polled only by its dispatcher.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_preparation_route_rule(plan, poll, result)))]
pub fn home_preparation_route<Receipt, Post>(
    plan: HomePreparationPlan<Receipt, Post>,
    poll: bool,
) -> HomePreparationStep<Receipt, Post> {
    match plan {
        HomePreparationPlan::Existing(receipt) => HomePreparationStep::Return(receipt),
        HomePreparationPlan::Create(post) if poll => HomePreparationStep::Poll(post),
        HomePreparationPlan::Create(_) => HomePreparationStep::Withhold,
    }
}

// Rule — The requested provider selects its original route, even when that route is missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selected_home_route_rule(native, local, hosted, result)))]
pub fn selected_home_route<T>(native: bool, local: Option<T>, hosted: Option<T>) -> Option<T> {
    if native { hosted } else { local }
}

// Rule — Only native Home finality may recognize the original recorded scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_finality_scope_rule(native, scope, result)))]
pub fn native_finality_scope<T>(native: bool, scope: Option<T>) -> Option<T> {
    if native { scope } else { None }
}

// Rule — A provider's default scope matches only the exact present recorded authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_scope_matches_rule(recorded, requested, result)))]
pub fn home_scope_matches(recorded: Option<&str>, requested: &str) -> bool {
    match recorded {
        Some(scope) => scope == requested,
        None => false,
    }
}

// Rule — The observed provider scope must exist and affirm the requested authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_scope_observed_rule(observed, result)))]
pub fn home_scope_observed(observed: Option<bool>) -> bool {
    matches!(observed, Some(true))
}
