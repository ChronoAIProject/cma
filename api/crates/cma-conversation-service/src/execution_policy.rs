//! Decisions about reusing command authority and lineage observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("execution_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreditAuthority<A, E> {
    Execute(A),
    Ordinary,
    Refuse(E),
}

// Rule — Execute with the exact issued authority. Only absence permits ordinary authorization, and an error is returned unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credit_authority_route_rule(read, result)))]
pub fn credit_authority_route<A, E>(read: Result<Option<A>, E>) -> CreditAuthority<A, E> {
    match read {
        Ok(Some(authority)) => CreditAuthority::Execute(authority),
        Ok(None) => CreditAuthority::Ordinary,
        Err(error) => CreditAuthority::Refuse(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct QueueLeaseWindow<'a> {
    pub expiry: &'a str,
    pub deadline: &'a str,
    pub expiry_second: Option<u64>,
    pub deadline_second: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandReadbackRoute {
    Reauthorize,
    ReadDurableClaim,
    ReuseInterruptClaim,
}

// Rule — Only current interrupt authority with a lease covering the queue window can skip readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_readback_route_rule(current, interrupt_target, window, result)))]
pub fn command_readback_route(
    current: bool,
    interrupt_target: bool,
    window: Option<QueueLeaseWindow<'_>>,
) -> CommandReadbackRoute {
    if !current {
        return CommandReadbackRoute::Reauthorize;
    }
    let covers_deadline = match window {
        Some(window) => {
            window.expiry == window.deadline
                || matches!((window.expiry_second, window.deadline_second), (Some(expiry), Some(deadline)) if expiry > deadline)
        }
        None => false,
    };
    if interrupt_target && covers_deadline {
        CommandReadbackRoute::ReuseInterruptClaim
    } else {
        CommandReadbackRoute::ReadDurableClaim
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CachedLineage {
    Eligible,
    WaitingForTurn,
    Incomplete,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CachedLineageRoute {
    UseCachedLineage,
    WaitForTurn,
    InspectCurrentLineage,
}

// Rule — Cached lineage can drive an eligible interrupt or ready ordinary append, and a turn wait wins over refetch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cached_lineage_route_rule(observed, interrupt, ordinary_append, startup, agent_ready, sandbox_active, result)))]
pub fn cached_lineage_route(
    observed: CachedLineage,
    interrupt: bool,
    ordinary_append: bool,
    startup: bool,
    agent_ready: bool,
    sandbox_active: bool,
) -> CachedLineageRoute {
    match observed {
        CachedLineage::WaitingForTurn => CachedLineageRoute::WaitForTurn,
        CachedLineage::Eligible
            if interrupt || ordinary_append && !startup && agent_ready && sandbox_active =>
        {
            CachedLineageRoute::UseCachedLineage
        }
        _ => CachedLineageRoute::InspectCurrentLineage,
    }
}

// Rule — An Interrupt is too late at or after its queue deadline, on either side of the dispatch attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interrupt_expiry_rule(interrupt, deadline, observed, result)))]
pub fn interrupt_queue_expired(
    interrupt: bool,
    deadline: Option<u64>,
    observed: Option<u64>,
) -> bool {
    interrupt
        && matches!((deadline, observed), (Some(deadline), Some(observed)) if observed >= deadline)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorizedCommandRoute {
    ReturnRevival,
    Execute,
    AttachSourceGuard,
    RefuseMissingGuard,
}

// Rule — Preserve a revival proof, and require a source guard for an executable continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authorized_command_route_rule(revival, continuation, guard_available, result)))]
pub fn authorized_command_route(
    revival: bool,
    continuation: bool,
    guard_available: bool,
) -> AuthorizedCommandRoute {
    if revival {
        AuthorizedCommandRoute::ReturnRevival
    } else if !continuation {
        AuthorizedCommandRoute::Execute
    } else if guard_available {
        AuthorizedCommandRoute::AttachSourceGuard
    } else {
        AuthorizedCommandRoute::RefuseMissingGuard
    }
}
