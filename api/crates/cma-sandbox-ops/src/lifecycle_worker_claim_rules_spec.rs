verus! {

pub open spec fn worker_agent_readiness_rule(status: AgentStatus, result: WorkerAgentReadiness) -> bool {
    let live = cma_sandbox_domain::status::agent_live(status, true);
    match result {
        WorkerAgentReadiness::Ready => live && !(status is Starting),
        WorkerAgentReadiness::Wait => status is Starting,
        WorkerAgentReadiness::Failed => !live && !(status is Starting),
    }
}

pub open spec fn worker_creation_fence_rule<F>(
    covered: bool, observed: Option<F>, result: WorkerCreationFence<F>,
) -> bool {
    match result {
        WorkerCreationFence::Legacy => !covered && observed.is_none(),
        WorkerCreationFence::CheckEpoch(fence) => covered && observed == Some(fence),
        WorkerCreationFence::Malformed => covered != observed.is_some(),
    }
}

pub open spec fn worker_fresh_sandbox_rule(
    requested_sandbox: bool, requested_workspace: bool, recorded_sandbox: bool,
    recorded_agent: bool, canary: bool, result: bool,
) -> bool {
    !result <==> (requested_sandbox || requested_workspace || recorded_sandbox || recorded_agent || canary)
}

}
