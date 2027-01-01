use cma_sandbox_domain::status::agent_live;

verus! {

pub open spec fn recovery_live_slot_rule(current: AgentStatus, next: AgentStatus, required: bool) -> bool {
    required == (agent_live(current, false) && agent_live(next, true))
}

pub open spec fn recovery_workspace_quota_rule(live: u64, limit: u8, refusal: Option<u8>) -> bool {
    match refusal {
        None => live < limit as u64,
        Some(reported) => live >= limit as u64
            && reported as int == if live as int <= u8::MAX as int { live as int } else { u8::MAX as int },
    }
}

}
