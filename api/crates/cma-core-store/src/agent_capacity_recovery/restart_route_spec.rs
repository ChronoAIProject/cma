verus! {

pub open spec fn recovery_restart_route_rule(
    segmented: bool, work: bool, publication: bool, status: AgentStatus, has_failure: bool,
    revision: u64, route: RestartRoute,
) -> bool {
    let absent = !work && !publication;
    let eligible = !segmented || (!has_failure && (status is Ready || status is Working || status is WaitingApproval));
    match route {
        RestartRoute::Ordinary(observed_revision) => absent && eligible && observed_revision == revision,
        RestartRoute::Deferred => (absent && !eligible) || (segmented && !work && publication),
        RestartRoute::InvalidEvidence => !segmented && !absent,
        RestartRoute::ReadRetained => segmented && work,
    }
}

}
