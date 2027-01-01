//! Preserve worker readiness and original creation claim admission.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_worker_claim_rules_spec.rs");

use cma_sandbox_domain::status::AgentStatus;
use crate::desktop_prepared_rules::desktop_agent_ready;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerAgentReadiness {
    Ready,
    Wait,
    Failed,
}

/// Rule — Starting alone waits; other live output is ready and a non-live Agent refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_agent_readiness_rule(status, result)))]
pub fn worker_agent_readiness(status: AgentStatus) -> WorkerAgentReadiness {
    if matches!(status, AgentStatus::Starting) {
        WorkerAgentReadiness::Wait
    } else if desktop_agent_ready(status) {
        WorkerAgentReadiness::Ready
    } else {
        WorkerAgentReadiness::Failed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerCreationFence<F> {
    Legacy,
    CheckEpoch(F),
    Malformed,
}

/// Rule — A covered claim must carry its own creation fence and an uncovered claim must not borrow one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_creation_fence_rule(covered, observed, result)))]
pub fn worker_creation_fence<F>(covered: bool, observed: Option<F>) -> WorkerCreationFence<F> {
    match (covered, observed) {
        (false, None) => WorkerCreationFence::Legacy,
        (true, Some(fence)) => WorkerCreationFence::CheckEpoch(fence),
        _ => WorkerCreationFence::Malformed,
    }
}

/// Rule — Fresh Sandbox handling requires a new request and no recorded parent, Agent or canary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_fresh_sandbox_rule(requested_sandbox, requested_workspace, recorded_sandbox, recorded_agent, canary, result)))]
pub fn worker_fresh_sandbox(
    requested_sandbox: bool,
    requested_workspace: bool,
    recorded_sandbox: bool,
    recorded_agent: bool,
    canary: bool,
) -> bool {
    !requested_sandbox && !requested_workspace && !recorded_sandbox && !recorded_agent && !canary
}
