//! Preserve scoped authorization and the complete original caller identity.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — An authorized read refers to the requested Agent only when its stored identity is exact.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_agent_identity_rule(requested, observed, result)))]
pub fn operation_agent_identity(requested: &str, observed: &str) -> bool {
    requested == observed
}

// Rule — If the retained Agent has a requested stop, refuse with its original status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_agent_stop_rule(status, stop_reason, result)))]
pub fn operation_agent_stop<R>(status: AgentStatus, stop_reason: Option<&R>) -> Result<(), AgentStatus> {
    match stop_reason {
        Some(_) => Err(status),
        None => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OperationCaller<'a> {
    pub subject: &'a str,
    pub grants: &'a [isize],
}

// Rule — Reuse the issuing Interrupt snapshot only for the original Agent and its exact active target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issued_interrupt_scope_rule(requested, observed, stopping, selected_turn, active_turn, result)))]
pub fn issued_interrupt_scope(
    requested: &str,
    observed: &str,
    stopping: bool,
    selected_turn: Option<u64>,
    active_turn: Option<u64>,
) -> bool {
    requested == observed && !stopping && selected_turn.is_some() && selected_turn == active_turn
}

// Rule — A scoped authority belongs to the same subject with the same complete set of grants in canonical order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_caller_rule(expected, current, result)))]
pub fn operation_caller(expected: OperationCaller<'_>, current: OperationCaller<'_>) -> bool {
    if expected.subject != current.subject || expected.grants.len() != current.grants.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= expected.grants.len(),
            expected.subject@ == current.subject@,
            expected.grants.len() == current.grants.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] expected.grants@[i] == current.grants@[i],
        decreases expected.grants.len() - index,
    ))]
    while index < expected.grants.len() {
        if expected.grants[index] != current.grants[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OperationAuthority<S, C> {
    Settings(S),
    Command(C),
    Personal,
}

// Rule — Prefer the captured settings authority, then the exact command authority, then the personal permission check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_authority_rule(settings, command, result)))]
pub fn operation_authority<S, C>(settings: Option<S>, command: Option<C>) -> OperationAuthority<S, C> {
    match (settings, command) {
        (Some(settings), _) => OperationAuthority::Settings(settings),
        (None, Some(command)) => OperationAuthority::Command(command),
        (None, None) => OperationAuthority::Personal,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AgentReadAccess {
    Scoped,
    Personal { interact: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentReadRefusal {
    NotFound,
    Stopped(AgentStatus),
}

// Rule — An unrecognized or inaccessible Agent is absent to the caller.
// Only an identified and authorized Agent may return its original stop status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authorized_operation_read_rule(requested, observed, access, status, stop_reason, result)))]
pub fn authorized_operation_read<R>(
    requested: &str,
    observed: &str,
    access: AgentReadAccess,
    status: AgentStatus,
    stop_reason: Option<&R>,
) -> Result<(), AgentReadRefusal> {
    if !operation_agent_identity(requested, observed)
        || matches!(access, AgentReadAccess::Personal { interact: false })
    {
        return Err(AgentReadRefusal::NotFound);
    }
    match operation_agent_stop(status, stop_reason) {
        Ok(()) => Ok(()),
        Err(status) => Err(AgentReadRefusal::Stopped(status)),
    }
}
