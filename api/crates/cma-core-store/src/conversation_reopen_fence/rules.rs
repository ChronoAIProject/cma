#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReopenPlan<R> {
    Stale,
    AgentThenSandbox(R),
    Sandbox,
}

// Rule — Stale authority refuses every write, owner restart requires its Agent fence before the parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_write_rule(current, owner_restart, result)))]
pub fn reopen_plan<R>(current: bool, owner_restart: Option<R>) -> ReopenPlan<R> {
    if !current {
        return ReopenPlan::Stale;
    }
    match owner_restart {
        Some(restart) => ReopenPlan::AgentThenSandbox(restart),
        None => ReopenPlan::Sandbox,
    }
}
