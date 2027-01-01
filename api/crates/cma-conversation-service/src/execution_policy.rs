//! Decisions about reusing command authority and lineage observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("execution_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReadbackClaim<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub holder: &'a str,
    pub fence: u64,
}

// Rule — The borrowed claim contains the exact Agent, command, holder and fence in their original fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures borrow_readback_claim_rule(agent, command, holder, fence, result)))]
pub fn borrow_readback_claim<'a>(
    agent: &'a String,
    command: &'a String,
    holder: &'a String,
    fence: u64,
) -> ReadbackClaim<'a> {
    ReadbackClaim {
        agent: agent.as_str(),
        command: command.as_str(),
        holder: holder.as_str(),
        fence,
    }
}

// Rule — The readback claim must have the exact Agent, command, holder and fence. Two absent claims also match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readback_claim_rule(expected, observed, result)))]
pub fn same_readback_claim(
    expected: Option<ReadbackClaim<'_>>,
    observed: Option<ReadbackClaim<'_>>,
) -> bool {
    match (expected, observed) {
        (None, None) => true,
        (Some(expected), Some(observed)) => {
            expected.agent == observed.agent
                && expected.command == observed.command
                && expected.holder == observed.holder
                && expected.fence == observed.fence
        }
        _ => false,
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
#[derive(Debug, PartialEq, Eq)]
pub enum CommandClaimRoute<A> {
    Reauthorize,
    ReadDurableClaim(A),
    ReuseInterruptClaim(A),
}

// Rule — Only an interrupt with the exact current authority and a covering lease skips durable readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_claim_route_rule(current, interrupt_target, window, result)))]
pub fn command_claim_route<A>(
    current: Option<A>,
    interrupt_target: bool,
    window: Option<QueueLeaseWindow<'_>>,
) -> CommandClaimRoute<A> {
    let route = command_readback_route(current.is_some(), interrupt_target, window);
    match (current, route) {
        (Some(authority), CommandReadbackRoute::ReuseInterruptClaim) => {
            CommandClaimRoute::ReuseInterruptClaim(authority)
        }
        (Some(authority), CommandReadbackRoute::ReadDurableClaim) => {
            CommandClaimRoute::ReadDurableClaim(authority)
        }
        _ => CommandClaimRoute::Reauthorize,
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
pub enum AuthorizedCommand<R, E> {
    Revive(R),
    Execute(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorizedCommandRoute<R, E, G> {
    ReturnRevival(R),
    Execute(E),
    AttachSourceGuard(E, G),
    RefuseMissingGuard,
}

// Rule — Return the exact revival proof or require the original guard for executable continuations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authorized_command_route_rule(authorization, continuation, guard, result)))]
pub fn authorized_command_route<R, E, G>(
    authorization: AuthorizedCommand<R, E>,
    continuation: bool,
    guard: Option<G>,
) -> AuthorizedCommandRoute<R, E, G> {
    match authorization {
        AuthorizedCommand::Revive(proof) => AuthorizedCommandRoute::ReturnRevival(proof),
        AuthorizedCommand::Execute(authority) if !continuation => {
            AuthorizedCommandRoute::Execute(authority)
        }
        AuthorizedCommand::Execute(authority) => match guard {
            Some(source) => AuthorizedCommandRoute::AttachSourceGuard(authority, source),
            None => AuthorizedCommandRoute::RefuseMissingGuard,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueuedAuthorityReadiness {
    Ready,
    NeedsPreparation,
}

// Rule — Readiness must carry the original proof or exact refusal from resource authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures queued_authority_readiness_rule(observed, result),
))]
pub fn queued_authority_readiness<R, E, F>(
    observed: Result<AuthorizedCommand<R, E>, F>,
) -> Result<(QueuedAuthorityReadiness, AuthorizedCommand<R, E>), F> {
    match observed {
        Ok(proof @ AuthorizedCommand::Execute(_)) => {
            Ok((QueuedAuthorityReadiness::Ready, proof))
        }
        Ok(proof @ AuthorizedCommand::Revive(_)) => {
            Ok((QueuedAuthorityReadiness::NeedsPreparation, proof))
        }
        Err(refusal) => Err(refusal),
    }
}

// Rule — Reauthorization may only use the original execution proof or exact refusal. Revival retries.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures requested_execution_authority_rule(observed, result),
))]
pub fn requested_execution_authority<R, E, C>(
    observed: Result<AuthorizedCommand<R, E>, Option<C>>,
) -> Result<E, Option<C>> {
    match observed {
        Ok(AuthorizedCommand::Execute(proof)) => Ok(proof),
        Ok(AuthorizedCommand::Revive(_)) => Err(None),
        Err(refusal) => Err(refusal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CommandDispatchObservation<E> {
    Completed,
    Conflict { expired: bool },
    OtherFailure(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandDispatchAction<E> {
    Finished,
    QueueTimeout,
    InspectCurrentTarget,
    Classify(E),
}

// Rule — A conflict after expiry times out. Only a conflict within the queue window rereads the target.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures command_dispatch_result_rule(observed, result),
))]
pub fn command_dispatch_result<E>(
    observed: CommandDispatchObservation<E>,
) -> CommandDispatchAction<E> {
    match observed {
        CommandDispatchObservation::Completed => CommandDispatchAction::Finished,
        CommandDispatchObservation::Conflict { expired: true } => CommandDispatchAction::QueueTimeout,
        CommandDispatchObservation::Conflict { expired: false } => {
            CommandDispatchAction::InspectCurrentTarget
        }
        CommandDispatchObservation::OtherFailure(error) => CommandDispatchAction::Classify(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictTargetOutcome<C> {
    Retry,
    Reject(C),
}

// Rule — Following a conflict, retry unless the current target gives a terminal refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures conflict_target_outcome_rule(observed, result),
))]
pub fn conflict_target_outcome<C>(observed: Result<(), Option<C>>) -> ConflictTargetOutcome<C> {
    match observed {
        Err(Some(code)) => ConflictTargetOutcome::Reject(code),
        Ok(()) | Err(None) => ConflictTargetOutcome::Retry,
    }
}

// Rule — Only the Agent in the current snapshot may be inspected with its original Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures current_command_target_rule(agent, sandbox, result),
))]
pub fn current_command_target<'a, A, S>(
    agent: Option<&'a A>,
    sandbox: &'a S,
) -> Option<(&'a A, &'a S)> {
    match agent {
        Some(agent) => Some((agent, sandbox)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerClaimReadiness<C> {
    Ready,
    Retry,
    Reject(C),
}

// Rule — An affirmative Trigger reply is Ready. Keep terminal refusals and retry other failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures trigger_claim_readiness_rule(observed, result),
))]
pub fn trigger_claim_readiness<C>(observed: Result<(), Option<C>>) -> TriggerClaimReadiness<C> {
    match observed {
        Ok(()) => TriggerClaimReadiness::Ready,
        Err(Some(code)) => TriggerClaimReadiness::Reject(code),
        Err(None) => TriggerClaimReadiness::Retry,
    }
}
