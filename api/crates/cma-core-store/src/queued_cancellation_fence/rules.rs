#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentUpdate<T> {
    Prepared(T),
    AddFence,
}

// Rule — Apply the exact prepared Agent update when present, otherwise write only the fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_agent_update_rule(prepared, result)))]
pub fn agent_update_plan<T>(prepared: Option<T>) -> AgentUpdate<T> {
    match prepared {
        Some(update) => AgentUpdate::Prepared(update),
        None => AgentUpdate::AddFence,
    }
}
