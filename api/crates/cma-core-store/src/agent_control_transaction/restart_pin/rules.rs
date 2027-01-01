//! Decide which effect of a running Restart may be pinned, for which runtime, and what its commit proves.
use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind, OpExecPhase};

use crate::agent_control_attempt::rules::Completion;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The authority of a Restart request, and the two Agents that its parts name.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct PinRequest<'a> {
    pub authority: u64,
    pub payload_agent: &'a str,
    pub attached_agent: &'a str,
}

/// One start of a runtime on the Home of its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct EffectRuntime<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

/// What the caller does with the pinned effect after its transaction.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PinEnd<W, E> {
    Unpinned,
    Pinned(W),
    ReadBack { write: W, error: E },
}

// Rule — An effect is pinned only for an executing Restart at the fence of its lease, and only when the payload and the attachment name its Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures restart_pin_request_rule(lease, agent, request, admitted)))]
pub fn pin_admitted(lease: &LeaseObservation<'_>, agent: &str, request: &PinRequest<'_>) -> bool {
    matches!(lease.kind, MajorOpKind::RestartAgent)
        && matches!(lease.phase, OpExecPhase::Executing)
        && request.authority == lease.fence
        && request.payload_agent == agent
        && request.attached_agent == request.payload_agent
}

// Rule — An effect goes only to the runtime that the Restart came from: the same Sandbox, generation, Home and boot.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures restart_pin_runtime_rule(named, source, same)))]
pub fn same_runtime(named: &EffectRuntime<'_>, source: &EffectRuntime<'_>) -> bool {
    named.sandbox == source.sandbox
        && named.generation == source.generation
        && named.home == source.home
        && named.boot == source.boot
}

// Rule — A committed effect is pinned, and one without an answer is read back. A transaction that wrote nothing pinned nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures restart_pin_end_rule(completion, end)))]
pub fn pin_end<W, E, P>(completion: Completion<(), W, E, P>) -> PinEnd<W, E> {
    match completion {
        Completion::Unchanged(()) => PinEnd::Unpinned,
        Completion::Committed(write) => PinEnd::Pinned(write),
        Completion::Unknown { write, error, .. } => PinEnd::ReadBack { write, error },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RunningRestartGuard<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub revision: i64,
    pub status: &'static str,
    pub lease_types: [&'static str; 2],
}

// Rule — Only the selected restarting Agent, owner and revision under a signed lease can supply a running Restart.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures restart_running_row_rule(agent, owner, revision, &row)))]
pub fn running_restart_guard<'a>(
    agent: &'a str,
    owner: &'a str,
    revision: i64,
) -> RunningRestartGuard<'a> {
    RunningRestartGuard {
        agent,
        owner,
        revision,
        status: "restarting",
        lease_types: ["long", "int"],
    }
}

// Rule — The last instant for pinning precedes the deadline by the entire rollback allowance.
#[cfg_attr(verus_keep_ghost, verus_spec(cutoff => ensures restart_pin_deadline_rule(deadline, headroom, cutoff)))]
pub fn pin_deadline(deadline: i64, headroom: i64) -> Option<i64> {
    if headroom < 0 {
        return None;
    }
    deadline.checked_sub(headroom)
}
