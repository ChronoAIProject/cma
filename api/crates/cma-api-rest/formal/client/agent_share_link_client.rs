use cma_api_rest::agent_share_link_rules::{
    agent_share_link_parts, agent_share_revocation, AgentShareRevocation,
};
use cma_types::{resource_access::ResourceSelector, AgentId, SandboxId};
use vstd::prelude::*;

verus! {

pub fn check_agent_share_link_parts(agent: AgentId, alternate: AgentId, sandbox: SandboxId) {
    let link = 41u16;
    let selected = agent_share_link_parts(ResourceSelector::Agent { agent_id: agent }, Some(link));
    assert(selected == Some((agent, link))); // checks agent_share_link_parts_rule with agent_share_link_client::check_agent_share_link_parts in agent_share_view_requires_the_original_agent_and_link
    let non_agent = agent_share_link_parts(ResourceSelector::Sandbox { sandbox_id: sandbox }, Some(link));
    let no_link = agent_share_link_parts::<u16>(ResourceSelector::Agent { agent_id: alternate }, None);
    assert(non_agent.is_none() && no_link.is_none());
}

pub fn check_agent_share_revocation(port: u16, command: u32) {
    let recorded = agent_share_revocation(Some(port), command);
    assert(recorded == AgentShareRevocation::Tracked(port, command)); // checks agent_share_revocation_rule with agent_share_link_client::check_agent_share_revocation in agent_share_revocation_preserves_the_command_and_backend
    let ordinary = agent_share_revocation::<u16, _>(None, command);
    assert(ordinary == AgentShareRevocation::Direct(command));
}

}
