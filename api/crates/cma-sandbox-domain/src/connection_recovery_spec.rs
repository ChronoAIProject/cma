verus! {

pub open spec fn agent_reattach_rule(agent: &ReattachAgent, result: bool) -> bool {
    result <==> {
        &&& agent.status is Ready || agent.status is Working || agent.status is WaitingApproval
        &&& !agent.stop_requested
        &&& agent.conversation is Some && agent.conversation->0.trimmed_bytes > 0 && agent.conversation->0.bytes <= 512
        &&& agent.runtime_generation is Some && agent.runtime_generation->0 > 0
        &&& agent.lease is Some ==> {
            &&& agent.lease->0.kind is Turn && agent.lease->0.phase is Executing
            &&& agent.lease->0.fence == agent.operation_fence
        }
    }
}

}
