//! Authorize the original Prepared startup before publishing Ready.

use super::startup_operation_id;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Agent};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_startup_spec.rs");

// formal: blocked — Borrow the original Agent, lease and unopened conversation before qualifying the startup. | Layer 2 Agent and derived operation key | create_rollback::prepared_startup::unpublished_prepared_startup | prepared_startup::unpublished_startup_uses_the_real_agent_and_lease
pub fn unpublished_prepared_agent(agent: &Agent, lease: &ActiveOpLease) -> bool {
    let expected = startup_operation_id(&agent.origin, &agent.owner, &agent.creation_key);
    unpublished_prepared_startup(
        &expected,
        &lease.observe(),
        agent.status,
        agent.requested_stop_reason.as_ref(),
        agent.conversation.conversation_id.as_deref(),
        agent.conversation.runtime_generation,
    )
}

/// An original admitted startup may publish only while Starting and untouched.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures unpublished_prepared_startup_result(expected, lease, status, stop, conversation, generation, allowed),
))]
pub fn unpublished_prepared_startup<S>(
    expected: &str,
    lease: &LeaseObservation<'_>,
    status: AgentStatus,
    stop: Option<&S>,
    conversation: Option<&str>,
    generation: Option<u64>,
) -> bool {
    lease.id == expected
        && matches!(lease.kind, MajorOpKind::StartAgent)
        && lease.fence == 1
        && lease.origin == 1
        && matches!(lease.phase, OpExecPhase::Executing)
        && matches!(status, AgentStatus::Starting)
        && stop.is_none()
        && conversation.is_none()
        && generation.is_none()
}
