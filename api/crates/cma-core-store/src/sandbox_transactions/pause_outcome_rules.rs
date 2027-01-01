//! Decide how a Pause ends and which Agents a cancelled one gives back.

use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("pause_outcome_rules_spec.rs");

/// Rule — Only an executing Pause of the Sandbox itself publishes its end.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures pause_ends_rule(resource, kind, phase, ends)))]
pub fn pause_ends(resource: &OperationResource, kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(resource, OperationResource::Sandbox)
        && matches!(kind, MajorOpKind::PauseSandbox)
        && matches!(phase, OpExecPhase::Executing)
}

/// Rule — Only a Pause of the Sandbox itself is cancelled, and only with its own proof. The proof is compared only for such a Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(cancelled =>
    requires resource is Sandbox && kind is PauseSandbox ==> proved.requires(()) && one_late(proved),
    ensures pause_cancelled_rule(resource, kind, proved, cancelled)
))]
pub fn pause_is_cancelled(
    resource: &OperationResource,
    kind: MajorOpKind,
    proved: impl FnOnce() -> bool,
) -> bool {
    matches!(resource, OperationResource::Sandbox)
        && matches!(kind, MajorOpKind::PauseSandbox)
        && proved()
}

/// Rule — A cancelled Pause gives back only an Agent that is still Paused at the generation of this Pause and has no turn and no turn timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(returns => ensures returned_agent_rule(status, stored, generation, turn, timeout, returns)))]
pub fn agent_returns<T, D>(
    status: AgentStatus,
    stored: Option<u64>,
    generation: u64,
    turn: Option<T>,
    timeout: Option<D>,
) -> bool {
    let current = match stored {
        Some(stored) => stored == generation,
        None => false,
    };
    matches!(status, AgentStatus::Paused) && current && turn.is_none() && timeout.is_none()
}

/// Rule — The command worker is woken only when a command was released.
#[cfg_attr(verus_keep_ghost, verus_spec(wakes => ensures command_wake_rule(released, wakes)))]
pub fn wakes_commands(released: u64) -> bool {
    released > 0
}
