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
    valid == (cma_sandbox_domain::status::agent_live(status, true) && !(status is Starting) && !has_lease
        && observed == requested && requested != 0)
}

pub open spec fn tool_open_pending_fence_rule(
    status: AgentStatus, lease: OpenLease, now: i64, expected: PendingOpenFence, valid: bool,
) -> bool {
    let takeover = expected.allow_starting_takeover && lease.kind is StartAgent && status is Starting;
    let authority = expected.current_origin == expected.expected_origin
        && (lease.fence == expected.expected_write || (takeover && expected.expected_write < lease.fence));
    valid == (lease.phase is Executing && authority && now < lease.expires_at && now < lease.deadline_at)
}

}
