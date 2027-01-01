use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_ops::lifecycle_worker_claim_rules::{
    worker_agent_readiness, worker_creation_fence, worker_fresh_sandbox, WorkerCreationFence,
};
use vstd::prelude::*;

verus! {

pub fn check_worker_agent_readiness_rule() {
    let starting = worker_agent_readiness(AgentStatus::Starting);
    let active = worker_agent_readiness(AgentStatus::Working);
    let paused = worker_agent_readiness(AgentStatus::Paused);
    let failed = worker_agent_readiness(AgentStatus::Failed);
    assert(starting is Wait && active is Ready && paused is Ready && failed is Failed); // checks worker_agent_readiness_rule with check_worker_agent_readiness_rule in lifecycle_readiness::worker_ready_wait_preserves_failure_timeout_and_original_status
}

pub fn check_worker_creation_fence_rule() {
    let legacy = worker_creation_fence(false, None::<u64>);
    let qualified = worker_creation_fence(true, Some(41u64));
    let missing = worker_creation_fence(true, None::<u64>);
    let foreign = worker_creation_fence(false, Some(41u64));
    let ghost exact = legacy is Legacy && missing is Malformed && foreign is Malformed
        && match qualified { WorkerCreationFence::CheckEpoch(fence) => fence == 41u64, _ => false };
    assert(exact); // checks worker_creation_fence_rule with check_worker_creation_fence_rule in lifecycle_readiness::worker_claim_keeps_exact_fence_and_fresh_evidence
}

pub fn check_worker_fresh_sandbox_rule() {
    let fresh = worker_fresh_sandbox(false, false, false, false, false);
    let requested_sandbox = worker_fresh_sandbox(true, false, false, false, false);
    let requested_workspace = worker_fresh_sandbox(false, true, false, false, false);
    let stored_sandbox = worker_fresh_sandbox(false, false, true, false, false);
    let stored_agent = worker_fresh_sandbox(false, false, false, true, false);
    let canary = worker_fresh_sandbox(false, false, false, false, true);
    let ghost exact = fresh && !requested_sandbox && !requested_workspace
        && !stored_sandbox && !stored_agent && !canary;
    assert(exact); // checks worker_fresh_sandbox_rule with check_worker_fresh_sandbox_rule in lifecycle_readiness::worker_claim_keeps_exact_fence_and_fresh_evidence
}

}
