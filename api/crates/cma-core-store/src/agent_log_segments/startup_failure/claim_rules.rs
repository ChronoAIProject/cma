//! Which claimed startup a rollback may end.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_rules_spec.rs");

use crate::agent_log_segments::startup_failure::scope_answer::rules::ScopeAnswer;
use cma_operation_runner::receiver::{ReceiverClaim, ReceiverQuiescence, ReceiverResource};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::AgentStatus,
    OpExecPhase,
};

/// The Agent of a claim with the parents that its own row names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimedAgent<'a> {
    pub id: &'a str,
    pub status: AgentStatus,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
}

/// The parents of a claim by their own identities, and the Agent that the Worktree names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimedParents<'a> {
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub worktree_agent: Option<&'a str>,
}

/// The runtime that the claimed Sandbox is bound to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimedRuntime<'a> {
    pub id: &'a str,
    pub boot: Option<&'a str>,
    pub generation: Option<u64>,
}

/// A startup claim belongs to an operation only with the same lease, rows, receiver and slot.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires crate::rules::answers_one_result_for(same_lease, leases.0, leases.1),
    ensures startup_claim_rule(leases, agent, parents, runtime, receiver, context, same_lease, matches),
))]
pub fn startup_claim_matches<'a, F: Fn(&'a ActiveOpLease, &'a ActiveOpLease) -> bool>(
    leases: (&'a ActiveOpLease, &'a ActiveOpLease),
    agent: &ClaimedAgent<'_>,
    parents: &ClaimedParents<'_>,
    runtime: Option<ClaimedRuntime<'_>>,
    receiver: Option<u64>,
    context: &ReceiverClaim<'_>,
    same_lease: F,
) -> bool {
    let Some(runtime) = runtime else {
        return false;
    };
    let lease = leases.0.observe();
    let rows = matches!(lease.kind, MajorOpKind::StartAgent)
        && matches!(agent.status, AgentStatus::Starting)
        && parents.sandbox == context.sandbox
        && agent.sandbox == parents.sandbox
        && agent.workspace == parents.workspace
        && agent.worktree == parents.worktree
        && matches!(parents.worktree_agent, Some(id) if id == agent.id)
        && matches!(context.resource, ReceiverResource::Agent(id) if id == agent.id);
    let bound = receiver == Some(context.epoch)
        && runtime.generation == Some(context.generation)
        && match context.target {
            ReceiverQuiescence::AgentSlot {
                runtime: id,
                boot,
                slot,
                fence,
            } => {
                id == runtime.id
                    && matches!(runtime.boot, Some(current) if current == boot)
                    && slot == agent.id
                    && fence == lease.fence
            }
            _ => false,
        };
    rows && bound && same_lease(leases.0, leases.1)
}

/// Whether a write waits only for the live lease, or for the deadline of the operation as well.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaseClock {
    Live,
    LiveBeforeDeadline,
}

/// The deadline ends only the execution. A rollback goes on while its lease is live.
#[cfg_attr(verus_keep_ghost, verus_spec(clock =>
    ensures startup_clock_rule(phase, clock),
))]
pub fn lease_clock(phase: OpExecPhase) -> LeaseClock {
    match phase {
        OpExecPhase::Executing => LeaseClock::LiveBeforeDeadline,
        OpExecPhase::FencingRollback => LeaseClock::Live,
    }
}

/// Only the running operation of the claim may hold its startup, and then only while it is current.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires crate::rules::answers_one_result(same_lease), crate::rules::answers_one_result(claimed),
    ensures startup_hold_admission_rule(phase, same_lease, claimed, admitted),
))]
pub fn hold_admitted(
    phase: OpExecPhase,
    same_lease: impl FnOnce() -> bool,
    claimed: impl FnOnce() -> bool,
) -> ScopeAnswer<bool> {
    if same_lease() && matches!(phase, OpExecPhase::Executing) && claimed() {
        ScopeAnswer::IfCurrent {
            current: true,
            lapsed: false,
        }
    } else {
        ScopeAnswer::Final(false)
    }
}

/// The parents of a starting Agent, with the fences that guard them.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupParents<'a, R, H, W, T> {
    pub sandbox_fence: Option<u64>,
    pub workspace_fence: Option<u64>,
    pub runtime: &'a R,
    pub home: &'a H,
    pub workspace: &'a W,
    pub worktree: &'a T,
}

/// A startup may write only below the parents it claimed and only while its scope is current.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires crate::rules::answers_one_result_for(same.0, held.runtime, claimed.runtime),
        crate::rules::answers_one_result_for(same.1, held.home, claimed.home),
        crate::rules::answers_one_result_for(same.2, held.workspace, claimed.workspace),
        crate::rules::answers_one_result_for(same.3, held.worktree, claimed.worktree),
    ensures startup_parents_rule(held, claimed, same, admitted),
))]
pub fn parents_admit<R, H, W, T>(
    held: &StartupParents<'_, R, H, W, T>,
    claimed: &StartupParents<'_, R, H, W, T>,
    same: (
        impl FnOnce(&R, &R) -> bool,
        impl FnOnce(&H, &H) -> bool,
        impl FnOnce(&W, &W) -> bool,
        impl FnOnce(&T, &T) -> bool,
    ),
) -> ScopeAnswer<bool> {
    let unchanged = held.sandbox_fence == claimed.sandbox_fence
        && held.workspace_fence == claimed.workspace_fence
        && (same.0)(held.runtime, claimed.runtime)
        && (same.1)(held.home, claimed.home)
        && (same.2)(held.workspace, claimed.workspace)
        && (same.3)(held.worktree, claimed.worktree);
    if unchanged {
        ScopeAnswer::IfCurrent {
            current: true,
            lapsed: false,
        }
    } else {
        ScopeAnswer::Final(false)
    }
}
