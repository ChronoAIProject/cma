//! Custody decisions for Agent share-link presentation and revocation.

use cma_types::{resource_access::ResourceSelector, AgentId};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_share_link_rules_spec.rs");

/// Present a link only for an Agent selector and a retained link record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_share_link_parts_rule(selector, link, result)))]
pub fn agent_share_link_parts<L>(selector: ResourceSelector, link: Option<L>) -> Option<(AgentId, L)> {
    match (selector, link) {
        (ResourceSelector::Agent { agent_id }, Some(link)) => Some((agent_id, link)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentShareRevocation<V, C> {
    Tracked(V, C),
    Direct(C),
}

/// Use the present revocation workflow for the exact command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_share_revocation_rule(workflow, command, result)))]
pub fn agent_share_revocation<V, C>(workflow: Option<V>, command: C) -> AgentShareRevocation<V, C> {
    match workflow {
        Some(workflow) => AgentShareRevocation::Tracked(workflow, command),
        None => AgentShareRevocation::Direct(command),
    }
}
