verus! {

pub open spec fn capture_sandbox_rule(
    status: SandboxStatus, in_flight: bool, parked_update: bool, result: bool,
) -> bool {
    let settled = status is Active || status is Paused || status is Failed || status is Retired;
    !result <==> parked_update || (!in_flight && settled)
}

pub open spec fn capture_workspace_rule(
    status: WorkspaceStatus, leased: bool, result: bool,
) -> bool {
    !result <==> !leased && (status is Ready || status is Removed || status is Failed)
}

pub open spec fn capture_agent_rule(
    status: AgentStatus, settled: bool, queued: usize, turn: Option<u64>, blocked: bool,
    deleted_at: Option<&str>, debt: usize, result: bool,
) -> bool {
    let common = settled && queued == 0 && !blocked;
    let historical = status is Deleted && deleted_at is Some && debt == 0;
    let idle = (status is Ready || status is Paused || status is Stopped || status is Failed)
        && turn is None;
    !result <==> common && (historical || idle)
}

}
