//! Decide whether the publication of an Agent touches the sign-in state of its Sandbox.
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — The Sandbox is read for a sign-in request, and for an Agent that becomes ready from its start.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sign_in_parent_rule(request, before, after, result)))]
pub fn reads_parent(request: bool, before: AgentStatus, after: AgentStatus) -> bool {
    request || (matches!(before, AgentStatus::Starting) && matches!(after, AgentStatus::Ready))
}

// Rule — A changed Sandbox is written. Without a change only a sign-in request writes the stored Sandbox again.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sign_in_write_rule(changed, stored, request, result)))]
pub fn written_parent<S>(changed: Option<S>, stored: S, request: bool) -> Option<S> {
    match changed {
        Some(next) => Some(next),
        None => {
            if request {
                Some(stored)
            } else {
                None
            }
        }
    }
}
