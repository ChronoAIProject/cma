verus! {

pub open spec fn tool_open_live_fence_rule(
    status: AgentStatus, lease: OpenLease, now: i64, fence: Option<u64>,
) -> bool {
    let active = status is Starting && lease.kind is StartAgent && lease.phase is Executing
        && now < lease.expires_at && now < lease.deadline_at;
    match fence {
        Some(observed) => active && observed == lease.fence,
        None => !active,
    }
}

pub open spec fn tool_open_settled_fence_rule(
    status: AgentStatus, has_lease: bool, observed: u64, requested: u64, valid: bool,
) -> bool {
    valid == (agent_live(status, true) && !(status is Starting) && !has_lease
        && observed == requested && requested != 0)
}

}
