//! Authorize the original Prepared startup before publishing Ready.

use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_startup_spec.rs");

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
