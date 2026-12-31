//! Which claimed startup a rollback may end.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_rules_spec.rs");

use cma_operation_runner::receiver::{ReceiverClaim, ReceiverQuiescence, ReceiverResource};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    status::AgentStatus,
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
    requires forall |pair: (&'a ActiveOpLease, &'a ActiveOpLease)| #[trigger] same_lease.requires(pair),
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
