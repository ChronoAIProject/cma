verus! {

pub open spec fn destructive_lane_settlement_rule(
    requested: &str, retained: &str, kind: MajorOpKind, status: AgentStatus, allowed: bool,
) -> bool {
    allowed == (requested@.len() > 0 && retained@ == requested@ && match status {
        AgentStatus::Stopping | AgentStatus::Stopped => kind is StopAgent,
        AgentStatus::Deleting | AgentStatus::Deleted =>
            kind is DeleteAgent || kind is RemoveWorkspace || kind is RetireSandbox,
        _ => false,
    })
}

}
