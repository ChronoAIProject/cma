verus! {

pub open spec fn agent_share_link_parts_rule<L>(
    selector: ResourceSelector, link: Option<L>, result: Option<(AgentId, L)>,
) -> bool {
    &&& (result.is_some() <==> (selector is Agent) && link.is_some())
    &&& (if let Some((agent_id, selected_link)) = result {
        selector == (ResourceSelector::Agent { agent_id }) && link == Some(selected_link)
    } else {
        true
    })
}

pub open spec fn agent_share_revocation_rule<V, C>(
    workflow: Option<V>, command: C, result: AgentShareRevocation<V, C>,
) -> bool {
    match result {
        AgentShareRevocation::Tracked(port, request) => workflow == Some(port) && request == command,
        AgentShareRevocation::Direct(request) => workflow.is_none() && request == command,
    }
}

}
