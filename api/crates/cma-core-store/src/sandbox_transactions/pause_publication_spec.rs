verus! {

pub open spec fn pause_publication_agent(
    sandbox: &str, owner: &str, agent: PauseAgentObservation,
) -> bool {
    &&& agent.sandbox@ == sandbox@
    &&& agent.owner@ == owner@
    &&& !(agent.status is Ready || agent.status is Working || agent.status is WaitingApproval)
    &&& !agent.has_active_turn
    &&& !agent.has_turn_timeout
}

pub open spec fn pause_publication_cohort(
    sandbox: &str, owner: &str, agents: Seq<PauseAgentObservation>, result: bool,
) -> bool {
    result == (forall |i: int| 0 <= i < agents.len()
        ==> pause_publication_agent(sandbox, owner, #[trigger] agents[i]))
}

}
